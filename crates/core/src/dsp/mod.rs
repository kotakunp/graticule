//! Signal-processing building blocks.

pub mod loudness;

use crate::util::{gain_to_db, SILENCE_DB};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::sync::Arc;

// ---------------------------------------------------------------------------------------------
// Biquad
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

pub enum FilterKind {
    Lowpass,
    Highpass,
    /// Constant 0 dB peak gain.
    Bandpass,
}

impl Biquad {
    pub fn new(kind: FilterKind, freq: f32, q: f32, sample_rate: f32) -> Self {
        let w = 2.0 * PI * (freq / sample_rate).clamp(1e-5, 0.49);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q.max(0.05));
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match kind {
            FilterKind::Lowpass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
            FilterKind::Highpass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
            FilterKind::Bandpass => (alpha, 0.0, -alpha),
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Replaces the coefficients but keeps the filter state, for click-free parameter changes.
    pub fn retune(&mut self, other: Biquad) {
        self.b0 = other.b0;
        self.b1 = other.b1;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Splits a signal into low / mid / high bands (used for multi-band coloring).
#[derive(Clone, Copy, Debug, Default)]
pub struct BandSplit {
    low: Biquad,
    high: Biquad,
}

impl BandSplit {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            low: Biquad::new(FilterKind::Lowpass, 200.0, 0.707, sample_rate),
            high: Biquad::new(FilterKind::Highpass, 2500.0, 0.707, sample_rate),
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> [f32; 3] {
        let low = self.low.process(x);
        let high = self.high.process(x);
        [low, x - low - high, high]
    }
}

// ---------------------------------------------------------------------------------------------
// FFT
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WindowKind {
    Hann,
    BlackmanHarris,
    FlatTop,
    Rectangular,
}

impl WindowKind {
    pub const ALL: &'static [WindowKind] = &[
        WindowKind::Hann,
        WindowKind::BlackmanHarris,
        WindowKind::FlatTop,
        WindowKind::Rectangular,
    ];

    pub fn label(self) -> &'static str {
        match self {
            WindowKind::Hann => "Hann",
            WindowKind::BlackmanHarris => "Blackman-Harris",
            WindowKind::FlatTop => "Flat top",
            WindowKind::Rectangular => "Rectangular",
        }
    }

    fn eval(self, i: usize, n: usize) -> f32 {
        let x = 2.0 * PI * i as f32 / n as f32;
        match self {
            WindowKind::Hann => 0.5 - 0.5 * x.cos(),
            WindowKind::BlackmanHarris => {
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos()
            }
            WindowKind::FlatTop => {
                0.21557895 - 0.41663158 * x.cos() + 0.277263158 * (2.0 * x).cos()
                    - 0.083578947 * (3.0 * x).cos()
                    + 0.006947368 * (4.0 * x).cos()
            }
            WindowKind::Rectangular => 1.0,
        }
    }
}

/// Windowed real FFT producing a power spectrum normalized so a full-scale sine reads 0 dB.
pub struct Fft {
    pub size: usize,
    pub window_kind: WindowKind,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    norm: f32,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    /// Power per bin (linear).
    pub power: Vec<f32>,
}

impl Fft {
    pub fn new(size: usize, window_kind: WindowKind) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window: Vec<f32> = (0..size).map(|i| window_kind.eval(i, size)).collect();
        let norm = 2.0 / window.iter().sum::<f32>();
        let output = fft.make_output_vec();
        let bins = output.len();
        Self {
            size,
            window_kind,
            input: vec![0.0; size],
            output,
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            norm,
            power: vec![0.0; bins],
        }
    }

    /// Analyzes `size` samples produced by `samples` (oldest first).
    pub fn run(&mut self, samples: impl Iterator<Item = f32>) {
        let mut n = 0;
        for (dst, (x, w)) in self.input.iter_mut().zip(samples.zip(self.window.iter())) {
            *dst = x * w;
            n += 1;
        }
        self.input[n..].fill(0.0);
        let _ = self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch);
        let nn = self.norm * self.norm;
        for (p, c) in self.power.iter_mut().zip(self.output.iter()) {
            *p = c.norm_sqr() * nn;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Analysis grid: a fixed log-frequency grid that all spectra are resampled onto, so curves can
// be stored, averaged, compared and overlaid regardless of FFT size or sample rate.
// ---------------------------------------------------------------------------------------------

pub const GRID_N: usize = 1024;
pub const GRID_MIN_HZ: f32 = 10.0;
pub const GRID_MAX_HZ: f32 = 40_000.0;

#[inline]
pub fn grid_freq(i: f32) -> f32 {
    GRID_MIN_HZ * (GRID_MAX_HZ / GRID_MIN_HZ).powf(i / (GRID_N - 1) as f32)
}

#[inline]
pub fn grid_pos(f: f32) -> f32 {
    (f.max(1e-3) / GRID_MIN_HZ).ln() / (GRID_MAX_HZ / GRID_MIN_HZ).ln() * (GRID_N - 1) as f32
}

/// Points per octave on the grid.
pub fn grid_per_octave() -> f32 {
    (GRID_N - 1) as f32 / (GRID_MAX_HZ / GRID_MIN_HZ).log2()
}

/// Linear interpolation of a grid curve at a frequency.
pub fn grid_sample(curve: &[f32], f: f32) -> f32 {
    if curve.len() != GRID_N {
        return SILENCE_DB;
    }
    let p = grid_pos(f).clamp(0.0, (GRID_N - 1) as f32);
    let i = p.floor() as usize;
    let j = (i + 1).min(GRID_N - 1);
    let t = p - i as f32;
    curve[i] + (curve[j] - curve[i]) * t
}

/// Maximum of a grid curve over a frequency band (falls back to interpolation for narrow bands).
pub fn grid_band_max(curve: &[f32], f_lo: f32, f_hi: f32) -> f32 {
    if curve.len() != GRID_N {
        return SILENCE_DB;
    }
    let a = grid_pos(f_lo).ceil().max(0.0) as usize;
    let b = (grid_pos(f_hi).floor().max(0.0) as usize).min(GRID_N - 1);
    if b >= a && a < GRID_N {
        curve[a..=b].iter().fold(f32::MIN, |m, &v| m.max(v))
    } else {
        grid_sample(curve, (f_lo * f_hi).sqrt())
    }
}

/// Mean power of a grid curve over a band, in dB.
pub fn grid_band_power(curve: &[f32], f_lo: f32, f_hi: f32) -> f32 {
    if curve.len() != GRID_N {
        return SILENCE_DB;
    }
    let a = grid_pos(f_lo).ceil().max(0.0) as usize;
    let b = (grid_pos(f_hi).floor().max(0.0) as usize).min(GRID_N - 1);
    if b >= a && a < GRID_N {
        let sum: f32 = curve[a..=b].iter().map(|&d| 10f32.powf(d / 10.0)).sum();
        crate::util::power_to_db(sum / (b - a + 1) as f32)
    } else {
        grid_sample(curve, (f_lo * f_hi).sqrt())
    }
}

#[derive(Clone, Copy)]
enum Pick {
    Range(u32, u32),
    Interp(f32),
    Above,
}

/// Precomputed mapping from FFT bins to grid points.
pub struct GridMap {
    key: (usize, u32),
    picks: Vec<Pick>,
}

impl Default for GridMap {
    fn default() -> Self {
        Self {
            key: (0, 0),
            picks: Vec::new(),
        }
    }
}

impl GridMap {
    fn ensure(&mut self, fft_size: usize, sample_rate: f32) {
        let key = (fft_size, sample_rate.to_bits());
        if self.key == key {
            return;
        }
        self.key = key;
        let bin_hz = sample_rate / fft_size as f32;
        let last = fft_size / 2;
        let nyquist = sample_rate * 0.5;
        self.picks = (0..GRID_N)
            .map(|i| {
                let f = grid_freq(i as f32);
                if f > nyquist {
                    return Pick::Above;
                }
                let lo = grid_freq(i as f32 - 0.5) / bin_hz;
                let hi = grid_freq(i as f32 + 0.5) / bin_hz;
                let a = lo.ceil().max(1.0) as usize;
                let b = (hi.floor() as usize).min(last);
                if b >= a {
                    Pick::Range(a as u32, b as u32)
                } else {
                    Pick::Interp((f / bin_hz).clamp(0.0, last as f32))
                }
            })
            .collect();
    }

    /// Resamples a power spectrum onto the grid, in dB. Wide bands take the maximum bin; narrow
    /// bands use Catmull-Rom interpolation of the dB spectrum.
    pub fn map(&mut self, power: &[f32], fft_size: usize, sample_rate: f32, out: &mut [f32]) {
        self.ensure(fft_size, sample_rate);
        let last = power.len() - 1;
        let db = |k: usize| crate::util::power_to_db(power[k.min(last)]);
        for (o, p) in out.iter_mut().zip(self.picks.iter()) {
            *o = match *p {
                Pick::Range(a, b) => {
                    let m = power[a as usize..=b as usize]
                        .iter()
                        .fold(0.0f32, |m, &v| m.max(v));
                    crate::util::power_to_db(m)
                }
                Pick::Interp(c) => {
                    let i = c.floor() as usize;
                    let t = c - i as f32;
                    let p0 = db(i.saturating_sub(1));
                    let p1 = db(i);
                    let p2 = db(i + 1);
                    let p3 = db(i + 2);
                    let t2 = t * t;
                    let t3 = t2 * t;
                    0.5 * ((2.0 * p1)
                        + (-p0 + p2) * t
                        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
                }
                Pick::Above => SILENCE_DB,
            };
        }
    }
}

/// Spectral tilt in dB for each grid point (0 dB at 1 kHz).
pub fn slope_curve(db_per_octave: f32) -> Vec<f32> {
    (0..GRID_N)
        .map(|i| db_per_octave * (grid_freq(i as f32) / 1000.0).log2())
        .collect()
}

/// Fractional-octave smoothing in the power domain (constant width on the log grid).
pub fn smooth_octaves(curve: &mut [f32], octaves: f32, scratch: &mut Vec<f64>) {
    let half = (octaves * grid_per_octave() * 0.5).round() as usize;
    if half == 0 || curve.len() != GRID_N {
        return;
    }
    scratch.clear();
    scratch.push(0.0);
    let mut acc = 0.0f64;
    for &d in curve.iter() {
        acc += 10f64.powf(d as f64 / 10.0);
        scratch.push(acc);
    }
    for i in 0..GRID_N {
        let a = i.saturating_sub(half);
        let b = (i + half + 1).min(GRID_N);
        let mean = (scratch[b] - scratch[a]) / (b - a) as f64;
        curve[i] = if mean > 1e-20 {
            (10.0 * mean.log10()) as f32
        } else {
            SILENCE_DB
        };
    }
}

/// Multi-resolution spectrum: large FFTs for the lows, smaller ones for faster highs, blended on
/// the grid.
pub struct MultiFft {
    ffts: Vec<Fft>,
    maps: Vec<GridMap>,
    tmp: Vec<Vec<f32>>,
    pub size: usize,
    pub multi: bool,
    pub window: WindowKind,
}

const CROSSOVERS: [f32; 2] = [350.0, 2800.0];

impl MultiFft {
    pub fn new(size: usize, multi: bool, window: WindowKind) -> Self {
        let size = size.clamp(256, 65536).next_power_of_two();
        let sizes: Vec<usize> = if multi {
            vec![size, (size / 4).max(256), (size / 16).max(256)]
        } else {
            vec![size]
        };
        Self {
            ffts: sizes.iter().map(|&s| Fft::new(s, window)).collect(),
            maps: sizes.iter().map(|_| GridMap::default()).collect(),
            tmp: sizes.iter().map(|_| vec![SILENCE_DB; GRID_N]).collect(),
            size,
            multi,
            window,
        }
    }

    pub fn matches(&self, size: usize, multi: bool, window: WindowKind) -> bool {
        self.size == size.clamp(256, 65536).next_power_of_two()
            && self.multi == multi
            && self.window == window
    }

    /// `get(n)` must return an iterator over the newest `n` samples, oldest first.
    pub fn analyze<I: Iterator<Item = f32>>(
        &mut self,
        mut get: impl FnMut(usize) -> I,
        sample_rate: f32,
        out: &mut [f32],
    ) {
        for (k, fft) in self.ffts.iter_mut().enumerate() {
            fft.run(get(fft.size));
            let size = fft.size;
            self.maps[k].map(&fft.power, size, sample_rate, &mut self.tmp[k]);
        }
        if self.ffts.len() == 1 {
            out.copy_from_slice(&self.tmp[0]);
            return;
        }
        // Blend across half an octave around each crossover.
        for (i, o) in out.iter_mut().enumerate() {
            let f = grid_freq(i as f32);
            let w = |xo: f32| ((f / xo).log2() / 0.5 + 0.5).clamp(0.0, 1.0);
            let w1 = w(CROSSOVERS[0]);
            let w2 = w(CROSSOVERS[1]);
            let a = self.tmp[0][i];
            let b = self.tmp[1][i];
            let c = self.tmp[2][i];
            let ab = a + (b - a) * w1;
            *o = ab + (c - ab) * w2;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pitch detection (YIN with FFT-based autocorrelation)
// ---------------------------------------------------------------------------------------------

pub struct Yin {
    n: usize,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    buf: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
    fa: Vec<Complex<f32>>,
    fb: Vec<Complex<f32>>,
    scratch_f: Vec<Complex<f32>>,
    scratch_i: Vec<Complex<f32>>,
    corr: Vec<f32>,
    diff: Vec<f32>,
    prefix: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PitchEstimate {
    pub freq: f32,
    pub confidence: f32,
    pub period_samples: f32,
}

impl Yin {
    /// `n` samples are analyzed; the lowest detectable frequency is `2 * sample_rate / n`.
    pub fn new(n: usize) -> Self {
        let n = n.next_power_of_two();
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(2 * n);
        let inv = planner.plan_fft_inverse(2 * n);
        Self {
            n,
            fa: fwd.make_output_vec(),
            fb: fwd.make_output_vec(),
            scratch_f: fwd.make_scratch_vec(),
            scratch_i: inv.make_scratch_vec(),
            fwd,
            inv,
            buf: vec![0.0; n],
            a: vec![0.0; 2 * n],
            b: vec![0.0; 2 * n],
            corr: vec![0.0; 2 * n],
            diff: vec![0.0; n / 2],
            prefix: vec![0.0; n + 1],
        }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    pub fn detect(
        &mut self,
        samples: impl Iterator<Item = f32>,
        sample_rate: f32,
        min_hz: f32,
        max_hz: f32,
    ) -> Option<PitchEstimate> {
        let n = self.n;
        let w = n / 2;
        for (d, s) in self.buf.iter_mut().zip(samples) {
            *d = s;
        }
        let rms = (self.buf.iter().map(|x| x * x).sum::<f32>() / n as f32).sqrt();
        if gain_to_db(rms) < -60.0 {
            return None;
        }
        self.a.fill(0.0);
        self.a[..w].copy_from_slice(&self.buf[..w]);
        self.b.fill(0.0);
        self.b[..n].copy_from_slice(&self.buf);
        let _ = self.fwd.process_with_scratch(&mut self.a, &mut self.fa, &mut self.scratch_f);
        let _ = self.fwd.process_with_scratch(&mut self.b, &mut self.fb, &mut self.scratch_f);
        for (x, y) in self.fa.iter_mut().zip(self.fb.iter()) {
            *x = x.conj() * y;
        }
        // The inverse transform requires purely real DC and Nyquist bins.
        self.fa[0].im = 0.0;
        let last = self.fa.len() - 1;
        self.fa[last].im = 0.0;
        let _ = self.inv.process_with_scratch(&mut self.fa, &mut self.corr, &mut self.scratch_i);
        let scale = 1.0 / (2 * n) as f32;

        self.prefix[0] = 0.0;
        for i in 0..n {
            self.prefix[i + 1] = self.prefix[i] + (self.buf[i] * self.buf[i]) as f64;
        }
        let e0 = self.prefix[w];
        let tau_min = ((sample_rate / max_hz) as usize).max(2);
        let tau_max = ((sample_rate / min_hz) as usize).min(w - 1);
        if tau_min + 2 >= tau_max {
            return None;
        }
        self.diff[0] = 1.0;
        let mut running = 0.0f64;
        for tau in 1..w {
            let et = self.prefix[tau + w] - self.prefix[tau];
            let d = (e0 + et - 2.0 * (self.corr[tau] * scale) as f64).max(0.0);
            running += d;
            self.diff[tau] = if running > 0.0 {
                (d * tau as f64 / running) as f32
            } else {
                1.0
            };
        }
        let threshold = 0.15;
        let mut best = None;
        let mut tau = tau_min;
        while tau < tau_max {
            if self.diff[tau] < threshold {
                while tau + 1 < tau_max && self.diff[tau + 1] < self.diff[tau] {
                    tau += 1;
                }
                best = Some(tau);
                break;
            }
            tau += 1;
        }
        let tau = match best {
            Some(t) => t,
            None => {
                // No dip under the threshold: take the global minimum if it's reasonably deep.
                let (t, v) = (tau_min..tau_max)
                    .map(|t| (t, self.diff[t]))
                    .fold((0, f32::MAX), |a, b| if b.1 < a.1 { b } else { a });
                if v > 0.35 {
                    return None;
                }
                t
            }
        };
        let (x0, x1, x2) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let denom = x0 - 2.0 * x1 + x2;
        let shift = if denom.abs() > 1e-9 {
            (0.5 * (x0 - x2) / denom).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let period = tau as f32 + shift;
        Some(PitchEstimate {
            freq: sample_rate / period,
            confidence: (1.0 - x1).clamp(0.0, 1.0),
            period_samples: period,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_sine_reads_zero_db() {
        let sr = 48_000.0;
        let mut fft = Fft::new(4096, WindowKind::FlatTop);
        let f = 1000.0;
        fft.run((0..4096).map(|i| (2.0 * PI * f * i as f32 / sr).sin()));
        let mut grid = vec![0.0; GRID_N];
        GridMap::default().map(&fft.power, 4096, sr, &mut grid);
        let v = grid_sample(&grid, f);
        assert!(v.abs() < 0.2, "{v}");
    }

    #[test]
    fn yin_finds_pitch() {
        let sr = 48_000.0;
        let mut yin = Yin::new(4096);
        for f in [55.0f32, 110.0, 440.0, 1234.0] {
            let est = yin
                .detect(
                    (0..4096).map(|i| {
                        let t = i as f32 / sr;
                        (2.0 * PI * f * t).sin() + 0.4 * (4.0 * PI * f * t).sin()
                    }),
                    sr,
                    30.0,
                    4000.0,
                )
                .expect("pitch");
            let cents = 1200.0 * (est.freq / f).log2();
            assert!(cents.abs() < 5.0, "{f}: {} ({cents} cents)", est.freq);
        }
    }

    #[test]
    fn smoothing_keeps_flat_curve() {
        let mut c = vec![-20.0; GRID_N];
        let mut s = Vec::new();
        smooth_octaves(&mut c, 1.0 / 3.0, &mut s);
        assert!(c.iter().all(|v| (v + 20.0).abs() < 1e-3));
    }
}
