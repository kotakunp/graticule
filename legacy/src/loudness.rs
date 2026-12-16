//! ITU-R BS.1770-4 / EBU R128 loudness and true-peak metering. Runs on the audio thread so that
//! integrated loudness keeps accumulating while the editor is closed.

use atomic_float::AtomicF32;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

const HIST_MIN_LUFS: f64 = -70.0;
const HIST_STEP: f64 = 0.1;
const HIST_BINS: usize = 800; // -70 to +10 LUFS
const SUBBLOCKS: usize = 30; // 30 * 100 ms = 3 s short-term window
const TP_PHASES: usize = 4;
const TP_TAPS: usize = 12;

/// Loudness values published by the audio thread. Loudness in LUFS, range in LU, true peak in
/// dBTP. `NEG_INFINITY` means "no measurement yet".
pub struct LoudnessShared {
    pub momentary: AtomicF32,
    pub short_term: AtomicF32,
    pub integrated: AtomicF32,
    pub range: AtomicF32,
    pub momentary_max: AtomicF32,
    pub short_term_max: AtomicF32,
    pub true_peak: [AtomicF32; 2],
    pub reset: AtomicBool,
}

impl LoudnessShared {
    pub fn new() -> Self {
        let ninf = || AtomicF32::new(f32::NEG_INFINITY);
        Self {
            momentary: ninf(),
            short_term: ninf(),
            integrated: ninf(),
            range: AtomicF32::new(0.0),
            momentary_max: ninf(),
            short_term_max: ninf(),
            true_peak: [ninf(), ninf()],
            reset: AtomicBool::new(false),
        }
    }
}

#[inline]
fn energy_to_lufs(energy: f64) -> f64 {
    if energy <= 0.0 {
        f64::NEG_INFINITY
    } else {
        -0.691 + 10.0 * energy.log10()
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// BS.1770 stage 1: high-shelf modelling the acoustic effect of the head.
    fn k_shelf(sample_rate: f64) -> Self {
        let f0 = 1681.974450955533;
        let gain_db = 3.999843853973347;
        let q = 0.7071752369554196;
        let k = (PI * f0 / sample_rate).tan();
        let vh = 10f64.powf(gain_db / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        Self {
            b0: (vh + vb * k / q + k * k) / a0,
            b1: 2.0 * (k * k - vh) / a0,
            b2: (vh - vb * k / q + k * k) / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
            ..Default::default()
        }
    }

    /// BS.1770 stage 2: RLB high-pass.
    fn k_highpass(sample_rate: f64) -> Self {
        let f0 = 38.13547087602444;
        let q = 0.5003270373238773;
        let k = (PI * f0 / sample_rate).tan();
        let a0 = 1.0 + k / q + k * k;
        Self {
            b0: 1.0,
            b1: -2.0,
            b2: 1.0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
            ..Default::default()
        }
    }

    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Loudness histogram used for gating. Storing the summed energy per bin keeps the gated means
/// exact; only the gate threshold itself is quantized to 0.1 LU.
struct Histogram {
    counts: [u32; HIST_BINS],
    energy: [f64; HIST_BINS],
}

impl Histogram {
    fn new() -> Box<Self> {
        Box::new(Self {
            counts: [0; HIST_BINS],
            energy: [0.0; HIST_BINS],
        })
    }

    fn clear(&mut self) {
        self.counts = [0; HIST_BINS];
        self.energy = [0.0; HIST_BINS];
    }

    #[inline]
    fn bin(lufs: f64) -> usize {
        (((lufs - HIST_MIN_LUFS) / HIST_STEP).floor() as isize).clamp(0, HIST_BINS as isize - 1)
            as usize
    }

    fn add(&mut self, energy: f64) {
        let lufs = energy_to_lufs(energy);
        if lufs < HIST_MIN_LUFS {
            return;
        }
        let b = Self::bin(lufs);
        self.counts[b] += 1;
        self.energy[b] += energy;
    }

    fn sum_from(&self, start: usize) -> (u64, f64) {
        let mut n = 0u64;
        let mut e = 0.0;
        for b in start..HIST_BINS {
            n += self.counts[b] as u64;
            e += self.energy[b];
        }
        (n, e)
    }

    /// Gated integrated loudness (absolute gate -70 LUFS, relative gate -10 LU).
    fn integrated(&self) -> f64 {
        let (n, e) = self.sum_from(0);
        if n == 0 {
            return f64::NEG_INFINITY;
        }
        let gate = energy_to_lufs(e / n as f64) - 10.0;
        let (n2, e2) = self.sum_from(Self::bin(gate.max(HIST_MIN_LUFS)));
        if n2 == 0 {
            f64::NEG_INFINITY
        } else {
            energy_to_lufs(e2 / n2 as f64)
        }
    }

    /// EBU Tech 3342 loudness range: 10th to 95th percentile of short-term loudness after a
    /// -20 LU relative gate.
    fn range(&self) -> f64 {
        let (n, e) = self.sum_from(0);
        if n == 0 {
            return 0.0;
        }
        let start = Self::bin((energy_to_lufs(e / n as f64) - 20.0).max(HIST_MIN_LUFS));
        let (n2, _) = self.sum_from(start);
        if n2 < 2 {
            return 0.0;
        }
        let lo_target = n2 as f64 * 0.10;
        let hi_target = n2 as f64 * 0.95;
        let mut cum = 0u64;
        let mut lo = None;
        let mut hi = start;
        for b in start..HIST_BINS {
            cum += self.counts[b] as u64;
            if lo.is_none() && cum as f64 > lo_target {
                lo = Some(b);
            }
            if cum as f64 >= hi_target {
                hi = b;
                break;
            }
        }
        (hi.saturating_sub(lo.unwrap_or(start))) as f64 * HIST_STEP
    }
}

/// 4x oversampling true-peak detector (windowed-sinc polyphase interpolator).
struct TruePeak {
    coeffs: [[f32; TP_TAPS]; TP_PHASES],
    history: [[f32; TP_TAPS]; 2],
}

impl TruePeak {
    fn new() -> Self {
        let n = TP_TAPS * TP_PHASES;
        let center = (n as f64 - 1.0) / 2.0;
        let mut coeffs = [[0.0f32; TP_TAPS]; TP_PHASES];
        for i in 0..n {
            let t = (i as f64 - center) / TP_PHASES as f64;
            let sinc = if t.abs() < 1e-9 {
                1.0
            } else {
                (PI * t).sin() / (PI * t)
            };
            let x = i as f64 / (n as f64 - 1.0);
            let window = 0.42 - 0.5 * (2.0 * PI * x).cos() + 0.08 * (4.0 * PI * x).cos();
            coeffs[i % TP_PHASES][i / TP_PHASES] = (sinc * window) as f32;
        }
        for phase in coeffs.iter_mut() {
            let sum: f32 = phase.iter().sum();
            for c in phase.iter_mut() {
                *c /= sum;
            }
        }
        Self {
            coeffs,
            history: [[0.0; TP_TAPS]; 2],
        }
    }

    #[inline]
    fn process(&mut self, channel: usize, x: f32) -> f32 {
        let h = &mut self.history[channel];
        h.copy_within(0..TP_TAPS - 1, 1);
        h[0] = x;
        let mut peak = x.abs();
        for phase in &self.coeffs {
            let y: f32 = phase.iter().zip(h.iter()).map(|(c, s)| c * s).sum();
            peak = peak.max(y.abs());
        }
        peak
    }

    fn clear(&mut self) {
        self.history = [[0.0; TP_TAPS]; 2];
    }
}

pub struct LoudnessMeter {
    shelf: [Biquad; 2],
    highpass: [Biquad; 2],
    subblock_len: usize,
    subblock_pos: usize,
    subblock_sum: f64,
    subblocks: [f64; SUBBLOCKS],
    subblock_idx: usize,
    subblock_count: usize,
    momentary_hist: Box<Histogram>,
    short_term_hist: Box<Histogram>,
    true_peak: TruePeak,
    true_peak_max: [f32; 2],
    momentary_max: f64,
    short_term_max: f64,
}

impl LoudnessMeter {
    pub fn new(sample_rate: f32) -> Self {
        let mut meter = Self {
            shelf: [Biquad::default(); 2],
            highpass: [Biquad::default(); 2],
            subblock_len: 4800,
            subblock_pos: 0,
            subblock_sum: 0.0,
            subblocks: [0.0; SUBBLOCKS],
            subblock_idx: 0,
            subblock_count: 0,
            momentary_hist: Histogram::new(),
            short_term_hist: Histogram::new(),
            true_peak: TruePeak::new(),
            true_peak_max: [0.0; 2],
            momentary_max: f64::NEG_INFINITY,
            short_term_max: f64::NEG_INFINITY,
        };
        meter.set_sample_rate(sample_rate);
        meter
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate as f64;
        self.shelf = [Biquad::k_shelf(sr); 2];
        self.highpass = [Biquad::k_highpass(sr); 2];
        self.subblock_len = ((sr * 0.1).round() as usize).max(1);
        self.true_peak.clear();
        self.reset();
    }

    /// Clears all accumulated measurements (integrated, range, maxima).
    pub fn reset(&mut self) {
        self.subblock_pos = 0;
        self.subblock_sum = 0.0;
        self.subblocks = [0.0; SUBBLOCKS];
        self.subblock_idx = 0;
        self.subblock_count = 0;
        self.momentary_hist.clear();
        self.short_term_hist.clear();
        self.true_peak_max = [0.0; 2];
        self.momentary_max = f64::NEG_INFINITY;
        self.short_term_max = f64::NEG_INFINITY;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, channels: usize, shared: &LoudnessShared) {
        let input = [l, r];
        let mut sum = 0.0;
        for ch in 0..channels {
            let y = self.highpass[ch].process(self.shelf[ch].process(input[ch] as f64));
            sum += y * y;
            let tp = self.true_peak.process(ch, input[ch]);
            if tp > self.true_peak_max[ch] {
                self.true_peak_max[ch] = tp;
            }
        }
        if channels == 1 {
            self.true_peak_max[1] = self.true_peak_max[0];
        }

        self.subblock_sum += sum;
        self.subblock_pos += 1;
        if self.subblock_pos >= self.subblock_len {
            self.finish_subblock(shared);
        }
    }

    fn mean_of_last(&self, n: usize) -> f64 {
        let mut sum = 0.0;
        for k in 0..n {
            sum += self.subblocks[(self.subblock_idx + SUBBLOCKS - 1 - k) % SUBBLOCKS];
        }
        sum / n as f64
    }

    fn finish_subblock(&mut self, shared: &LoudnessShared) {
        self.subblocks[self.subblock_idx] = self.subblock_sum / self.subblock_len as f64;
        self.subblock_idx = (self.subblock_idx + 1) % SUBBLOCKS;
        self.subblock_count = (self.subblock_count + 1).min(SUBBLOCKS);
        self.subblock_pos = 0;
        self.subblock_sum = 0.0;

        let mut momentary = f64::NEG_INFINITY;
        let mut short_term = f64::NEG_INFINITY;
        if self.subblock_count >= 4 {
            let m = self.mean_of_last(4);
            self.momentary_hist.add(m);
            momentary = energy_to_lufs(m);
            self.momentary_max = self.momentary_max.max(momentary);

            // Short-term is shown with a partial window during warm-up, but only full 3 s
            // windows count towards the loudness range.
            let s = self.mean_of_last(self.subblock_count);
            short_term = energy_to_lufs(s);
            if self.subblock_count >= SUBBLOCKS {
                self.short_term_hist.add(s);
                self.short_term_max = self.short_term_max.max(short_term);
            }
        }

        shared.momentary.store(momentary as f32, Ordering::Relaxed);
        shared.short_term.store(short_term as f32, Ordering::Relaxed);
        shared
            .integrated
            .store(self.momentary_hist.integrated() as f32, Ordering::Relaxed);
        shared
            .range
            .store(self.short_term_hist.range() as f32, Ordering::Relaxed);
        shared
            .momentary_max
            .store(self.momentary_max as f32, Ordering::Relaxed);
        shared
            .short_term_max
            .store(self.short_term_max as f32, Ordering::Relaxed);
        for ch in 0..2 {
            shared.true_peak[ch].store(
                20.0 * self.true_peak_max[ch].log10(),
                Ordering::Relaxed,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_sine(
        meter: &mut LoudnessMeter,
        shared: &LoudnessShared,
        sample_rate: f32,
        seconds: f32,
        dbfs: f32,
        freq: f32,
    ) {
        let amp = 10f32.powf(dbfs / 20.0);
        let n = (sample_rate * seconds) as usize;
        for i in 0..n {
            let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sample_rate).sin();
            meter.process(x, x, 2, shared);
        }
    }

    #[test]
    fn ebu_3341_stereo_sine_reads_minus_23() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let shared = LoudnessShared::new();
            let mut meter = LoudnessMeter::new(sr);
            feed_sine(&mut meter, &shared, sr, 20.0, -23.0, 997.0);
            let i = shared.integrated.load(Ordering::Relaxed);
            let m = shared.momentary.load(Ordering::Relaxed);
            let s = shared.short_term.load(Ordering::Relaxed);
            assert!((i + 23.0).abs() < 0.1, "integrated {i} at {sr}");
            assert!((m + 23.0).abs() < 0.1, "momentary {m} at {sr}");
            assert!((s + 23.0).abs() < 0.1, "short-term {s} at {sr}");
        }
    }

    #[test]
    fn ebu_3342_loudness_range_is_10_lu() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr);
        feed_sine(&mut meter, &shared, sr, 20.0, -20.0, 1000.0);
        feed_sine(&mut meter, &shared, sr, 20.0, -30.0, 1000.0);
        let lra = shared.range.load(Ordering::Relaxed);
        assert!((lra - 10.0).abs() < 1.0, "LRA {lra}");
    }

    #[test]
    fn true_peak_detects_intersample_peaks() {
        // A sine at fs/4 sampled 45 degrees off its peaks: sample peak is -3 dB, true peak 0 dB.
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(48_000.0);
        let mut sample_peak = 0.0f32;
        for n in 0..48_000 {
            let phase = std::f32::consts::FRAC_PI_2 * (n % 4) as f32;
            let x = (phase + std::f32::consts::FRAC_PI_4).sin();
            sample_peak = sample_peak.max(x.abs());
            meter.process(x, x, 2, &shared);
        }
        let tp = shared.true_peak[0].load(Ordering::Relaxed);
        assert!((20.0 * sample_peak.log10() + 3.01).abs() < 0.05);
        assert!(tp.abs() < 0.3, "true peak {tp}");
    }

    #[test]
    fn reset_clears_integrated() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr);
        feed_sine(&mut meter, &shared, sr, 5.0, -10.0, 1000.0);
        meter.reset();
        feed_sine(&mut meter, &shared, sr, 5.0, -30.0, 1000.0);
        let i = shared.integrated.load(Ordering::Relaxed);
        assert!((i + 30.0).abs() < 0.2, "integrated {i}");
    }
}
