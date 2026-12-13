use crate::audio::{Ring, State};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use symphonia::core::dsp::{complex::Complex, fft::Fft};
pub const SIZES: [usize; 7] = [512, 1024, 2048, 4096, 8192, 16384, 32768];
pub const BINS: usize = 128;
pub const HISTORY: usize = 144;
pub fn valid(size: usize) -> usize {
    if SIZES.contains(&size) {
        size
    } else {
        4096
    }
}
pub struct Spectrum {
    fft: Fft,
    window: Vec<f32>,
    buf: Vec<Complex>,
    last: Instant,
    pub rate: u32,
    pub bars: [f32; BINS],
    pub history: Vec<f32>,
    pub revision: u64,
    source: Option<Arc<Ring>>,
    position: usize,
}
impl Spectrum {
    pub fn new(size: usize) -> Self {
        let n = valid(size);
        let window = (0..n)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
            .collect();
        Self {
            fft: Fft::new(n),
            window,
            buf: vec![Complex::default(); n],
            last: Instant::now(),
            rate: 0,
            bars: [0.; BINS],
            history: vec![0.; HISTORY * BINS],
            revision: 0,
            source: None,
            position: 0,
        }
    }
    pub fn size(&self) -> usize {
        self.buf.len()
    }
    pub fn tick(&mut self, s: &State) {
        let ring = s.ring.as_ref().filter(|_| s.playing);
        let changed = match (&self.source, ring) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.source = ring.cloned();
            self.rate = if ring.is_some() { s.rate } else { 0 };
            self.bars.fill(0.);
            self.history.fill(0.);
            self.position = 0;
            self.revision += 1;
        }
        let Some(ring) = ring else { return };
        if s.paused || self.last.elapsed() < Duration::from_millis(31) {
            return;
        }
        let end = ring.consumed().saturating_sub(s.latency_frames);
        if end <= self.position {
            return;
        }
        self.position = end;
        self.last = Instant::now();
        let n = self.size();
        let mut power = vec![0f32; n / 2 + 1];
        // Preserve anti-phase stereo and multichannel content by combining powers, not samples.
        for ch in 0..ring.channels() {
            let pad = n.saturating_sub(end);
            self.buf[..pad].fill(Complex::default());
            for i in pad..n {
                let x = ring.sample(end + i - n, ch);
                self.buf[i] = Complex::new(
                    if x.is_finite() {
                        x * self.window[i]
                    } else {
                        0.
                    },
                    0.,
                );
            }
            self.fft.fft_inplace(&mut self.buf);
            for (v, x) in power.iter_mut().zip(&self.buf) {
                *v = v.max(x.re * x.re + x.im * x.im)
            }
        }
        self.update(&power);
    }
    pub fn max_hz(&self) -> f32 {
        if self.rate == 0 {
            20000.
        } else {
            (self.rate as f32 / 2.).min(20000.)
        }
    }
    fn update(&mut self, power: &[f32]) {
        let n = self.size() as f32;
        let mut bins = [0f32; BINS];
        let step = self.rate as f32 / n;
        let max = self.max_hz();
        for (k, &v) in power.iter().enumerate().skip(1) {
            let hz = k as f32 * step;
            // Project the entire FFT bin onto the logarithmic axis. Low bins
            // span multiple display columns, high bins share a column.
            let left = hz - step / 2.;
            let right = hz + step / 2.;
            if right <= 20. {
                continue;
            }
            if left >= max {
                break;
            }
            let col = |f: f32| {
                let x = (f.clamp(20., max) / 20.).ln() / (max / 20.).ln();
                ((x * BINS as f32) as usize).min(BINS - 1)
            };
            // Correct Hann coherent gain and display the -90..0 dBFS range.
            let db = 10. * (v * 16. / (n * n)).max(1e-12).log10();
            for cell in &mut bins[col(left)..=col(right)] {
                *cell = cell.max(((db + 90.) / 90.).clamp(0., 1.))
            }
        }
        for (b, v) in self.bars.iter_mut().zip(bins) {
            *b = v.max(*b - 0.035)
        }
        self.history.copy_within(BINS.., 0);
        self.history[(HISTORY - 1) * BINS..].copy_from_slice(&bins);
        self.revision += 1;
    }
}
