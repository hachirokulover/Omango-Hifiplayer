use anyhow::{bail, ensure, Result};
use std::{fs::File, io::ErrorKind, path::Path};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::Decoder as Codec,
    errors::Error,
    formats::{FormatReader, SeekMode, SeekTo},
    io::MediaSourceStream,
    probe::Hint,
};
use windows::{
    core::{GUID, HSTRING, PROPVARIANT},
    Win32::{Media::MediaFoundation::*, System::Com::*},
};

pub struct Runtime;
impl Runtime {
    pub fn new() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e.into());
            }
            Ok(Self)
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize()
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    pub bits: u32,
    pub frames: u64,
}
impl Format {
    pub fn duration(self) -> f64 {
        self.frames as f64 / self.rate as f64
    }
}
enum Source {
    Dsd(Box<crate::dsd::Dsd>),
    Rust(Box<dyn FormatReader>, Box<dyn Codec>, u32),
    Media(IMFSourceReader),
}
pub struct Decoder {
    src: Source,
    pub fmt: Format,
    pos: u64,
    end: u64,
    skip: Option<u64>,
}
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

impl Decoder {
    pub fn open(path: &Path) -> Result<Self> {
        let ext = crate::ext(path);
        let (src, fmt) = if crate::dsd::is_dsd(path) {
            let (dec, fmt) = crate::dsd::Dsd::open(path)?;
            (Source::Dsd(Box::new(dec)), fmt)
        } else if matches!(ext.as_str(), "wav" | "flac" | "mp3") {
            let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
            let mut hint = Hint::new();
            hint.with_extension(&ext);
            let file = symphonia::default::get_probe()
                .format(&hint, stream, &Default::default(), &Default::default())?
                .format;
            let track = file
                .default_track()
                .ok_or_else(|| anyhow::anyhow!("无音轨"))?;
            let p = &track.codec_params;
            let fmt = Format {
                rate: p.sample_rate.unwrap_or_default(),
                channels: p.channels.map_or(0, |c| c.count()),
                bits: p.bits_per_sample.unwrap_or_default(),
                frames: p.n_frames.unwrap_or_default(),
            };
            let codec = symphonia::default::get_codecs().make(p, &Default::default())?;
            let id = track.id;
            (Source::Rust(file, codec, id), fmt)
        } else {
            unsafe {
                ensure!(path.is_file(), "无法访问音频文件");
                let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
                r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                r.SetStreamSelection(AUDIO, true)?;
                let native = r.GetNativeMediaType(AUDIO, 0)?;
                let mt = MFCreateMediaType()?;
                mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
                for k in [MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AUDIO_NUM_CHANNELS] {
                    if let Ok(n) = native.GetUINT32(&k) {
                        mt.SetUINT32(&k, n)?
                    }
                }
                r.SetCurrentMediaType(AUDIO, None, &mt)?;
                let mt = r.GetCurrentMediaType(AUDIO)?;
                let rate = mt.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
                let duration = r
                    .GetPresentationAttribute(
                        MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                        &MF_PD_DURATION,
                    )
                    .ok()
                    .and_then(|v| u64::try_from(&v).ok())
                    .unwrap_or_default();
                let fmt = Format {
                    rate,
                    channels: mt.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize,
                    bits: native.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0),
                    frames: (duration as f64 * rate as f64 / 1e7).round() as u64,
                };
                (Source::Media(r), fmt)
            }
        };
        ensure!(
            (8000..=768000).contains(&fmt.rate) && (1..=8).contains(&fmt.channels),
            "不支持的声道数或采样率"
        );
        Ok(Self {
            src,
            fmt,
            pos: 0,
            end: if fmt.frames > 0 { fmt.frames } else { u64::MAX },
            skip: None,
        })
    }
    pub fn dsd_rate(&self) -> Option<u32> {
        if let Source::Dsd(d) = &self.src {
            Some(d.rate())
        } else {
            None
        }
    }
    // All CUE boundaries are rounded from the absolute frame index, never accumulated.
    pub fn range(&mut self, start: i64, end: i64, offset: f64) -> Result<f64> {
        let rate = self.fmt.rate as f64;
        let first = (start as f64 * rate / 75.).round() as u64;
        if end >= 0 {
            self.end = (end as f64 * rate / 75.).round() as u64;
            ensure!(self.end <= self.fmt.frames, "分轨超出音频范围")
        }
        ensure!(first < self.end, "无效的分轨范围");
        self.pos = (first.saturating_add((offset * rate).round() as u64)).min(self.end - 1);
        if self.pos > 0 {
            match &mut self.src {
                Source::Dsd(d) => d.seek(self.pos),
                Source::Rust(file, codec, id) => {
                    file.seek(
                        SeekMode::Accurate,
                        SeekTo::TimeStamp {
                            ts: self.pos,
                            track_id: *id,
                        },
                    )?;
                    codec.reset();
                }
                Source::Media(r) => unsafe {
                    r.SetCurrentPosition(
                        &GUID::zeroed(),
                        &PROPVARIANT::from((self.pos as f64 * 1e7 / rate) as i64),
                    )?
                },
            }
            self.skip = Some(self.pos);
        }
        Ok(if self.end == u64::MAX {
            0.
        } else {
            (self.end - first) as f64 / rate
        })
    }
    pub fn read(&mut self) -> Result<Vec<f32>> {
        let ch = self.fmt.channels;
        while self.pos < self.end {
            let (ts, mut data) = match &mut self.src {
                Source::Dsd(d) => {
                    let samples = d.read(self.end)?;
                    if samples.is_empty() {
                        break;
                    }
                    (self.pos, samples)
                }
                Source::Rust(file, codec, id) => {
                    let packet = match file.next_packet() {
                        Ok(p) => p,
                        Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
                        Err(e) => return Err(e.into()),
                    };
                    if packet.track_id() != *id {
                        continue;
                    }
                    let buf = codec.decode(&packet)?;
                    ensure!(
                        buf.spec().channels.count() == ch && buf.spec().rate == self.fmt.rate,
                        "音频格式发生变化"
                    );
                    let mut pcm = SampleBuffer::<f32>::new(buf.capacity() as u64, *buf.spec());
                    pcm.copy_interleaved_ref(buf);
                    (packet.ts(), pcm.samples().to_vec())
                }
                Source::Media(r) => unsafe {
                    let (mut flags, mut time, mut sample) = (0, 0, None);
                    r.ReadSample(
                        AUDIO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut time),
                        Some(&mut sample),
                    )?;
                    if flags & 0x21 != 0 {
                        bail!("Windows 解码失败或格式发生变化")
                    }
                    let Some(sample) = sample else {
                        if flags & 2 != 0 {
                            break;
                        }
                        continue;
                    };
                    let buf = sample.ConvertToContiguousBuffer()?;
                    let (mut ptr, mut n) = (std::ptr::null_mut(), 0);
                    buf.Lock(&mut ptr, None, Some(&mut n))?;
                    // Copy while the Media Foundation buffer is locked.
                    let v = if n == 0 || ptr.is_null() {
                        vec![]
                    } else {
                        std::slice::from_raw_parts(ptr, n as usize)
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .collect()
                    };
                    buf.Unlock()?;
                    ((time as f64 * self.fmt.rate as f64 / 1e7).round() as u64, v)
                },
            };
            if data.is_empty() {
                continue;
            }
            if let Some(target) = self.skip {
                let skip = target.saturating_sub(ts);
                if skip >= (data.len() / ch) as u64 {
                    continue;
                }
                data.drain(..skip as usize * ch);
                self.skip = None;
            }
            let frames = ((data.len() / ch) as u64).min(self.end - self.pos);
            data.truncate(frames as usize * ch);
            self.pos += frames;
            return Ok(data);
        }
        Ok(vec![])
    }
}
