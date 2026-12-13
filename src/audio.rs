use crate::decoder::{Decoder, Format, Runtime};
use anyhow::{bail, ensure, Result};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
        mpsc::*,
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{GUID, HSTRING},
    Win32::{
        Media::Audio::*,
        System::Com::*,
        UI::{Shell::PropertiesSystem::PROPERTYKEY, WindowsAndMessaging::*},
    },
};
#[path = "asio.rs"]
mod asio;

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub key: String,
}
pub fn devices() -> Vec<Device> {
    let mut out = vec![
        Device {
            name: "WASAPI 共享 · 系统默认".into(),
            key: "0:".into(),
        },
        Device {
            name: "WASAPI 独占 · 系统默认".into(),
            key: "1:".into(),
        },
    ];
    unsafe {
        if let Ok(list) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .and_then(|e| e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE))
        {
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(dev) = list.Item(i) else { continue };
                let Ok(p) = dev.GetId() else { continue };
                let id = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0.cast()));
                let key = PROPERTYKEY {
                    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                    pid: 14,
                };
                let name = dev
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|s| s.GetValue(&key))
                    .map(|p| p.to_string())
                    .unwrap_or_else(|_| id.clone());
                for (n, label) in ["共享", "独占"].iter().enumerate() {
                    out.push(Device {
                        name: format!("{label} · {name}"),
                        key: format!("{n}:{id}"),
                    })
                }
            }
        }
    }
    asio::enumerate(&mut out);
    out
}

#[derive(Clone, Copy)]
struct Layout {
    bytes: usize,
    bits: u32,
    float: bool,
    big: bool,
}
impl Layout {
    fn write(self, out: &mut [u8], x: f32) {
        let x = if x.is_finite() { x } else { 0. };
        let word = if self.float {
            if self.bytes == 4 {
                x.to_bits() as u64
            } else {
                (x as f64).to_bits()
            }
        } else {
            let m = 1i64 << (self.bits - 1);
            ((x as f64 * m as f64).round() as i64).clamp(-m, m - 1) as u64
        };
        if self.big {
            out.copy_from_slice(&word.to_be_bytes()[8 - self.bytes..])
        } else {
            out.copy_from_slice(&word.to_le_bytes()[..self.bytes])
        }
    }
}
const CAP: usize = 131072;
// Single producer, single consumer. Commit complete interleaved frames only.
#[derive(Debug)]
pub(crate) struct Ring {
    data: Box<[AtomicU32]>,
    ch: usize,
    read: AtomicUsize,
    write: AtomicUsize,
    paused: AtomicBool,
    gain: AtomicU32,
}
impl Ring {
    fn new(ch: usize, gain: f32, paused: bool) -> Self {
        Self {
            data: (0..CAP * ch).map(|_| AtomicU32::new(0)).collect(),
            ch,
            read: 0.into(),
            write: 0.into(),
            paused: paused.into(),
            gain: gain.to_bits().into(),
        }
    }
    // The producer leaves half of the ring free. Recent consumed frames can
    // be sampled by the UI without copying data in either output callback.
    pub fn consumed(&self) -> usize {
        self.read.load(Acquire)
    }
    pub fn channels(&self) -> usize {
        self.ch
    }
    pub fn sample(&self, i: usize, c: usize) -> f32 {
        f32::from_bits(self.data[(i % CAP) * self.ch + c].load(Relaxed))
    }
    fn available(&self) -> usize {
        self.write.load(Acquire) - self.read.load(Acquire)
    }
    fn push(&self, v: &[f32]) -> usize {
        let w = self.write.load(Relaxed);
        let n = (CAP / 2 - self.available()).min(v.len() / self.ch);
        for (i, x) in v[..n * self.ch].iter().enumerate() {
            self.data[(w * self.ch + i) % self.data.len()].store(x.to_bits(), Relaxed)
        }
        self.write.store(w + n, Release);
        n * self.ch
    }
    fn render(&self, n: usize, mut put: impl FnMut(usize, usize, f32)) {
        let r = self.read.load(Relaxed);
        let count = if self.paused.load(Relaxed) {
            0
        } else {
            self.available().min(n)
        };
        let volume = f32::from_bits(self.gain.load(Relaxed));

        for i in 0..n {
            for c in 0..self.ch {
                let x = if i < count {
                    f32::from_bits(self.data[((r + i) % CAP) * self.ch + c].load(Relaxed)) * volume
                } else {
                    0.
                };

                put(i, c, x)
            }
        }

        self.read.store(r + count, Release)
    }
}

struct Wasapi {
    client: IAudioClient,
    render: IAudioRenderClient,
    size: u32,
    layout: Layout,
}
impl Drop for Wasapi {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
impl Wasapi {
    fn open(fmt: Format, key: &str) -> Result<Self> {
        unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = if key.len() == 2 {
                e.GetDefaultAudioEndpoint(eRender, eMultimedia)?
            } else {
                e.GetDevice(&HSTRING::from(&key[2..]))?
            };
            let mut client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let exclusive = key.starts_with('1');
            let mode = if exclusive {
                AUDCLNT_SHAREMODE_EXCLUSIVE
            } else {
                AUDCLNT_SHAREMODE_SHARED
            };
            let flags = if exclusive {
                0
            } else {
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            };
            for (bits, float) in [(32, true), (32, false), (24, false), (16, false)] {
                let layout = Layout {
                    bytes: bits as usize / 8,
                    bits,
                    float,
                    big: false,
                };
                let stride = (layout.bytes * fmt.channels) as u16;
                let wave = WAVEFORMATEXTENSIBLE {
                    Format: WAVEFORMATEX {
                        wFormatTag: 0xfffe,
                        nChannels: fmt.channels as u16,
                        nSamplesPerSec: fmt.rate,
                        nAvgBytesPerSec: fmt.rate * stride as u32,
                        nBlockAlign: stride,
                        wBitsPerSample: bits as u16,
                        cbSize: 22,
                    },
                    Samples: WAVEFORMATEXTENSIBLE_0 {
                        wValidBitsPerSample: bits as u16,
                    },
                    dwChannelMask: [0, 4, 3, 7, 0x33, 0x37, 0x3f, 0x13f, 0x63f][fmt.channels],
                    SubFormat: GUID::from_u128(if float {
                        0x00000003_0000_0010_8000_00aa00389b71
                    } else {
                        0x00000001_0000_0010_8000_00aa00389b71
                    }),
                };
                let p = std::ptr::addr_of!(wave.Format);
                if exclusive && client.IsFormatSupported(mode, p, None).0 != 0 {
                    continue;
                }
                let init = client.Initialize(mode, flags, 600000, 0, p, None);
                if init
                    .as_ref()
                    .is_err_and(|e| e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED)
                {
                    let duration =
                        (client.GetBufferSize()? as f64 * 1e7 / fmt.rate as f64).round() as i64;
                    drop(client);
                    client = dev.Activate(CLSCTX_ALL, None)?;
                    client.Initialize(mode, flags, duration, 0, p, None)?;
                } else {
                    init?
                }
                let size = client.GetBufferSize()?;
                let render = client.GetService()?;
                return Ok(Self {
                    client,
                    render,
                    size,
                    layout,
                });
            }
            bail!("设备不支持此采样率的独占播放")
        }
    }
    fn fill(&self, ring: &Ring) -> Result<()> {
        unsafe {
            let n = self.size.saturating_sub(self.client.GetCurrentPadding()?);
            if n == 0 {
                return Ok(());
            }
            let b = self.layout.bytes;
            let dst =
                std::slice::from_raw_parts_mut(self.render.GetBuffer(n)?, n as usize * ring.ch * b);
            ring.render(n as usize, |i, c, x| {
                let j = (i * ring.ch + c) * b;
                self.layout.write(&mut dst[j..j + b], x)
            });
            self.render.ReleaseBuffer(n, 0)?;
            Ok(())
        }
    }
}

enum Output {
    Was(Wasapi),
    Asio(asio::Stream),
}
struct Stream {
    out: Output,
    ring: Arc<Ring>,
    decoder: Decoder,
    pending: Vec<f32>,
    used: usize,
    eof: bool,
    base: f64,
    latency: f64,
    drain: Option<Instant>,
}
#[derive(Clone, Debug, Default)]
pub struct State {
    pub playing: bool,
    pub paused: bool,
    pub serial: u64,
    pub ended: bool,
    pub position: f64,
    pub duration: f64,
    pub info: String,
    pub ring: Option<Arc<Ring>>,
    pub rate: u32,
    pub latency_frames: usize,
    pub error: String,
}
#[derive(Clone, Default)]
pub struct Song {
    pub path: PathBuf,
    pub start: i64,
    pub end: i64,
}
pub enum Cmd {
    Play(Song, u64),
    Pause,
    Stop,
    Seek(f64),
    Device(String),
    Gain(f32),
    Exit,
}
pub struct Engine {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<State>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Engine {
    pub fn new(key: String, hwnd: isize) -> Self {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let view = state.clone();
        let worker = thread::spawn(move || {
            if let Err(e) = run(rx, &view, key, hwnd) {
                view.lock().unwrap().error = e.to_string()
            }
        });
        Self {
            tx,
            state,
            worker: Some(worker),
        }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.send(Cmd::Exit);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn feed(
    dec: &mut Decoder,
    ring: &Ring,
    pending: &mut Vec<f32>,
    used: &mut usize,
    eof: &mut bool,
) -> Result<()> {
    while !*eof && ring.available() < CAP / 2 {
        if *used == pending.len() {
            *pending = dec.read()?;
            *used = 0;
            if pending.is_empty() {
                *eof = true;
                break;
            }
        }
        *used += ring.push(&pending[*used..]);
    }
    Ok(())
}
impl Stream {
    fn open(song: &Song, key: &str, gain: f32, s: &mut State, hwnd: isize) -> Result<Self> {
        let mut decoder = Decoder::open(&song.path)?;
        let f = decoder.fmt;
        s.duration = decoder.range(song.start, song.end, s.position)?;
        let ring = Arc::new(Ring::new(f.channels, gain, s.paused));
        let (mut pending, mut used, mut eof) = (vec![], 0, false);
        feed(&mut decoder, &ring, &mut pending, &mut used, &mut eof)?;
        ensure!(ring.available() > 0, "没有可播放的音频");
        let (out, latency, name) = if let Some(id) = key.strip_prefix("2:") {
            let a = asio::Stream::open(id, f, ring.clone(), hwnd)?;
            let latency = a.latency;
            (Output::Asio(a), latency, "ASIO".to_string())
        } else {
            let w = Wasapi::open(f, key)?;
            let latency = w.size as f64 / f.rate as f64;
            let name = format!(
                "WASAPI {} · {} bit",
                if key.starts_with('1') {
                    "独占"
                } else {
                    "共享"
                },
                w.layout.bits
            );
            w.fill(&ring)?;
            unsafe { w.client.Start()? }
            (Output::Was(w), latency, name)
        };
        s.info = if let Some(rate) = decoder.dsd_rate() {
            format!("DSD{} → PCM {} Hz · {name}", rate / 44100, f.rate)
        } else {
            format!("{name} · {} Hz", f.rate)
        };
        s.ring = Some(ring.clone());
        s.rate = f.rate;
        s.latency_frames = (latency * f.rate as f64) as usize;
        s.playing = true;
        Ok(Self {
            out,
            ring,
            decoder,
            pending,
            used,
            eof,
            base: s.position,
            latency,
            drain: None,
        })
    }
    fn tick(&mut self, s: &mut State) -> Result<bool> {
        feed(
            &mut self.decoder,
            &self.ring,
            &mut self.pending,
            &mut self.used,
            &mut self.eof,
        )?;
        match &self.out {
            Output::Was(w) => w.fill(&self.ring)?,
            Output::Asio(a) => ensure!(!a.fault(), "ASIO 设备已重置，请重新播放"),
        }

        s.position = self.base
            + (self.ring.read.load(Acquire) as f64 / self.decoder.fmt.rate as f64 - self.latency)
                .max(0.);
        if self.eof && self.ring.available() == 0 && !s.paused {
            return Ok(self
                .drain
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_secs_f64()
                > self.latency + 0.03);
        }
        self.drain = None;
        Ok(false)
    }
}
fn run(rx: Receiver<Cmd>, view: &Mutex<State>, mut key: String, hwnd: isize) -> Result<()> {
    let _rt = Runtime::new()?;
    let mut state = State::default();
    let mut gain = 1.;
    let mut song = Song::default();
    let mut stream: Option<Stream> = None;
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let mut reopen = false;
        let wait = if stream.is_some() { 3 } else { 60 };
        let cmd = rx.recv_timeout(Duration::from_millis(wait));
        if matches!(cmd, Err(RecvTimeoutError::Disconnected)) {
            break;
        }
        for c in cmd.into_iter().chain(rx.try_iter()) {
            match c {
                Cmd::Exit => return Ok(()),
                Cmd::Play(t, serial) => {
                    song = t;
                    state = State {
                        serial,
                        ..Default::default()
                    };
                    reopen = true
                }
                Cmd::Stop => {
                    stream = None;
                    state = State::default();
                    reopen = false
                }
                Cmd::Pause if state.playing || reopen => {
                    state.paused = !state.paused;
                    if let Some(a) = &stream {
                        a.ring.paused.store(state.paused, Release)
                    }
                }
                Cmd::Seek(t) if state.playing => {
                    state.position = t.clamp(0., (state.duration - 0.001).max(0.));
                    reopen = true
                }
                Cmd::Device(d) => {
                    key = d;
                    reopen |= state.playing
                }
                Cmd::Gain(v) => {
                    gain = v.clamp(0., 1.);
                    if let Some(a) = &stream {
                        a.ring.gain.store(gain.to_bits(), Release)
                    }
                }
                _ => {}
            }
        }
        let result = (|| -> Result<()> {
            if reopen {
                drop(stream.take());
                stream = Some(Stream::open(&song, &key, gain, &mut state, hwnd)?)
            }
            if let Some(a) = &mut stream {
                if a.tick(&mut state)? {
                    stream = None;
                    state.playing = false;
                    state.ended = true;
                    state.position = state.duration;
                    state.ring = None;
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            stream = None;
            state = State {
                serial: state.serial,
                error: format!("{e:#}"),
                ..Default::default()
            }
        }
        view.lock().unwrap().clone_from(&state);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::spectrum::{Spectrum, BINS, SIZES};
    #[test]
    fn fft_tracks_stereo_and_clears() {
        let rate = 48000;
        let r = Arc::new(Ring::new(2, 1., false));
        let signal = (0..32768)
            .flat_map(|i| {
                let v = 0.5 * (i as f32 * std::f32::consts::TAU / 32.).sin();
                [v, -v]
            })
            .collect::<Vec<_>>();
        r.push(&signal);
        r.render(32768, |_, _, _| {});
        let mut s = State {
            playing: true,
            ring: Some(r),
            rate,
            ..Default::default()
        };
        for size in SIZES {
            let mut spectrum = Spectrum::new(size);
            std::thread::sleep(Duration::from_millis(35));
            spectrum.tick(&s);
            let (i, peak) = spectrum
                .bars
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap();
            let freq = 20. * 1000_f32.powf((i as f32 + 0.5) / BINS as f32);
            assert!((freq - 1500.).abs() < 50.);
            assert!((peak * 90. - 90. + 6.02).abs() < 0.03);
            s.paused = true;
            let rev = spectrum.revision;
            spectrum.tick(&s);
            assert_eq!(spectrum.revision, rev);
            s.paused = false;
            spectrum.tick(&State::default());
            assert!(spectrum.history.iter().all(|v| *v == 0.));
        }
    }
}
