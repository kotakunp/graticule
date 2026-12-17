//! ITU-R BS.1770-4 / EBU R128 loudness and true-peak metering for up to 8 channels. Runs on the
//! audio thread so that integrated loudness keeps accumulating while the editor is closed.

use atomic_float::AtomicF32;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const MAX_CHANNELS: usize = 8;
const HIST_MIN_LUFS: f64 = -70.0;
const HIST_STEP: f64 = 0.1;
const HIST_BINS: usize = 800; // -70 to +10 LUFS
const SUBBLOCKS: usize = 30; // 30 * 100 ms = 3 s short-term window
const TP_PHASES: usize = 4;
const TP_TAPS: usize = 12;
/// 3 hours of 100 ms loudness readings.
pub const LOG_CAPACITY: usize = 108_000;
pub const LOG_RATE_HZ: f32 = 10.0;

/// Per-100 ms loudness readings kept in a lock-free ring, readable from any thread.
pub struct LoudnessLog {
    momentary: Box<[AtomicF32]>,
    short_term: Box<[AtomicF32]>,
    integrated: Box<[AtomicF32]>,
    /// Generation that wrote each slot; lets `clear` invalidate old entries without touching
    /// the whole ring (which would not be real-time safe on the audio thread).
    stamps: Box<[AtomicU32]>,
    generation: AtomicU32,
    written: AtomicUsize,
}

#[derive(Clone, Copy, Debug)]
pub struct LogEntry {
    pub momentary: f32,
    pub short_term: f32,
    pub integrated: f32,
}

impl Default for LogEntry {
    fn default() -> Self {
        Self { momentary: f32::NEG_INFINITY, short_term: f32::NEG_INFINITY, integrated: f32::NEG_INFINITY }
    }
}

impl LoudnessLog {
    fn new() -> Self {
        let mk = || (0..LOG_CAPACITY).map(|_| AtomicF32::new(f32::NEG_INFINITY)).collect();
        Self {
            momentary: mk(),
            short_term: mk(),
            integrated: mk(),
            stamps: (0..LOG_CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            generation: AtomicU32::new(1),
            written: AtomicUsize::new(0),
        }
    }

    fn push(&self, e: LogEntry) {
        let generation = self.generation.load(Ordering::Acquire);
        let n = self.written.load(Ordering::Relaxed);
        let i = n % LOG_CAPACITY;
        self.momentary[i].store(e.momentary, Ordering::Relaxed);
        self.short_term[i].store(e.short_term, Ordering::Relaxed);
        self.integrated[i].store(e.integrated, Ordering::Relaxed);
        self.stamps[i].store(generation, Ordering::Release);
        self.written.store(n + 1, Ordering::Release);
    }

    pub fn clear(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.written.store(0, Ordering::Release);
    }

    /// Total number of entries ever written since the last clear (entries older than
    /// `LOG_CAPACITY` are gone).
    pub fn written(&self) -> usize {
        self.written.load(Ordering::Acquire)
    }

    pub fn available(&self) -> usize {
        self.written().min(LOG_CAPACITY)
    }

    fn read_entry(&self, index: usize, generation: u32) -> LogEntry {
        let i = index % LOG_CAPACITY;
        if self.stamps[i].load(Ordering::Acquire) != generation {
            return LogEntry::default();
        }
        LogEntry {
            momentary: self.momentary[i].load(Ordering::Relaxed),
            short_term: self.short_term[i].load(Ordering::Relaxed),
            integrated: self.integrated[i].load(Ordering::Relaxed),
        }
    }

    /// Entry by absolute index (as counted by `written`).
    pub fn get(&self, index: usize) -> LogEntry {
        let generation = self.generation.load(Ordering::Acquire);
        self.read_entry(index, generation)
    }

    /// The newest `n` entries, oldest first.
    pub fn latest(&self, n: usize) -> Vec<LogEntry> {
        for _ in 0..2 {
            let generation = self.generation.load(Ordering::Acquire);
            let w = self.written();
            if self.generation.load(Ordering::Acquire) != generation {
                continue;
            }
            let n = n.min(w.min(LOG_CAPACITY));
            return (w - n..w).map(|i| self.read_entry(i, generation)).collect();
        }
        Vec::new()
    }
}

/// Loudness values published by the metering thread. Loudness in LUFS, range in LU, peaks in
/// dB. `NEG_INFINITY` means "no measurement yet".
pub struct LoudnessShared {
    pub momentary: AtomicF32,
    pub short_term: AtomicF32,
    pub integrated: AtomicF32,
    pub range: AtomicF32,
    pub momentary_max: AtomicF32,
    pub short_term_max: AtomicF32,
    /// Maximum true peak per channel since reset, dBTP.
    pub true_peak: [AtomicF32; MAX_CHANNELS],
    /// Maximum sample peak per channel since reset, dBFS.
    pub sample_peak: [AtomicF32; MAX_CHANNELS],
    /// Seconds of audio that counted towards integrated loudness.
    pub measured_s: AtomicF32,
    pub reset: AtomicBool,
    pub resets: AtomicU64,
    pub log: LoudnessLog,
}

impl Default for LoudnessShared {
    fn default() -> Self {
        Self::new()
    }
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
            true_peak: std::array::from_fn(|_| ninf()),
            sample_peak: std::array::from_fn(|_| ninf()),
            measured_s: AtomicF32::new(0.0),
            reset: AtomicBool::new(false),
            resets: AtomicU64::new(0),
            log: LoudnessLog::new(),
        }
    }

    pub fn request_reset(&self) {
        self.reset.store(true, Ordering::Release);
    }

    pub fn max_true_peak(&self, channels: usize) -> f32 {
        (0..channels.clamp(1, MAX_CHANNELS)).map(|c| self.true_peak[c].load(Ordering::Relaxed)).fold(f32::NEG_INFINITY, f32::max)
    }

    pub fn max_sample_peak(&self, channels: usize) -> f32 {
        (0..channels.clamp(1, MAX_CHANNELS)).map(|c| self.sample_peak[c].load(Ordering::Relaxed)).fold(f32::NEG_INFINITY, f32::max)
    }

    pub fn snapshot(&self, channels: usize) -> LoudnessSnapshot {
        let l = |a: &AtomicF32| a.load(Ordering::Relaxed);
        LoudnessSnapshot {
            momentary: l(&self.momentary),
            short_term: l(&self.short_term),
            integrated: l(&self.integrated),
            range: l(&self.range),
            momentary_max: l(&self.momentary_max),
            short_term_max: l(&self.short_term_max),
            true_peak: self.max_true_peak(channels),
            sample_peak: self.max_sample_peak(channels),
            measured_s: l(&self.measured_s),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LoudnessSnapshot {
    pub momentary: f32,
    pub short_term: f32,
    pub integrated: f32,
    pub range: f32,
    pub momentary_max: f32,
    pub short_term_max: f32,
    pub true_peak: f32,
    pub sample_peak: f32,
    pub measured_s: f32,
}

impl LoudnessSnapshot {
    /// Peak to loudness ratio (max true peak minus integrated loudness).
    pub fn plr(&self) -> f32 {
        self.true_peak - self.integrated
    }
}

/// BS.1770 channel weights for a channel count, following the usual host channel orders
/// (L R C LFE Ls Rs [Lb Rb]). LFE is excluded and surrounds get +1.5 dB.
pub fn channel_weights(channels: usize) -> [f64; MAX_CHANNELS] {
    let mut w = [0.0; MAX_CHANNELS];
    match channels {
        0 => {}
        1 => w[0] = 1.0,
        2 => {
            w[0] = 1.0;
            w[1] = 1.0
        }
        3 => w[..3].fill(1.0),
        4 => {
            w[..2].fill(1.0);
            w[2..4].fill(1.41)
        }
        5 => {
            w[..3].fill(1.0);
            w[3..5].fill(1.41)
        }
        n => {
            w[..3].fill(1.0);
            w[3] = 0.0;
            for x in w.iter_mut().take(n.min(MAX_CHANNELS)).skip(4) {
                *x = 1.41;
            }
        }
    }
    w
}

pub fn channel_names(channels: usize) -> &'static [&'static str] {
    match channels {
        1 => &["M"],
        2 => &["L", "R"],
        3 => &["L", "R", "C"],
        4 => &["L", "R", "Ls", "Rs"],
        5 => &["L", "R", "C", "Ls", "Rs"],
        6 => &["L", "R", "C", "LFE", "Ls", "Rs"],
        7 => &["L", "R", "C", "LFE", "Ls", "Rs", "Cs"],
        _ => &["L", "R", "C", "LFE", "Lss", "Rss", "Lrs", "Rrs"],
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
struct Biquad64 {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad64 {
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
        Self { b0: 1.0, b1: -2.0, b2: 1.0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q + k * k) / a0, ..Default::default() }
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
pub struct Histogram {
    counts: [u32; HIST_BINS],
    energy: [f64; HIST_BINS],
}

impl Histogram {
    fn new() -> Box<Self> {
        Box::new(Self { counts: [0; HIST_BINS], energy: [0.0; HIST_BINS] })
    }

    fn clear(&mut self) {
        self.counts = [0; HIST_BINS];
        self.energy = [0.0; HIST_BINS];
    }

    #[inline]
    fn bin(lufs: f64) -> usize {
        (((lufs - HIST_MIN_LUFS) / HIST_STEP).floor() as isize).clamp(0, HIST_BINS as isize - 1) as usize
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

    /// Short-term loudness distribution as (LUFS, count) pairs with non-zero counts.
    pub fn distribution(&self) -> Vec<(f32, u32)> {
        (0..HIST_BINS).filter(|&b| self.counts[b] > 0).map(|b| ((HIST_MIN_LUFS + b as f64 * HIST_STEP) as f32, self.counts[b])).collect()
    }
}

/// 4x oversampling true-peak detector (windowed-sinc polyphase interpolator).
struct TruePeak {
    coeffs: [[f32; TP_TAPS]; TP_PHASES],
    history: [[f32; TP_TAPS]; MAX_CHANNELS],
}

impl TruePeak {
    fn new() -> Self {
        let n = TP_TAPS * TP_PHASES;
        let center = (n as f64 - 1.0) / 2.0;
        let mut coeffs = [[0.0f32; TP_TAPS]; TP_PHASES];
        for i in 0..n {
            let t = (i as f64 - center) / TP_PHASES as f64;
            let sinc = if t.abs() < 1e-9 { 1.0 } else { (PI * t).sin() / (PI * t) };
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
        Self { coeffs, history: [[0.0; TP_TAPS]; MAX_CHANNELS] }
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
        self.history = [[0.0; TP_TAPS]; MAX_CHANNELS];
    }
}

pub struct LoudnessMeter {
    shelf: [Biquad64; MAX_CHANNELS],
    highpass: [Biquad64; MAX_CHANNELS],
    weights: [f64; MAX_CHANNELS],
    channels: usize,
    subblock_len: usize,
    subblock_pos: usize,
    subblock_sum: f64,
    subblocks: [f64; SUBBLOCKS],
    subblock_idx: usize,
    subblock_count: usize,
    momentary_hist: Box<Histogram>,
    short_term_hist: Box<Histogram>,
    true_peak: TruePeak,
    true_peak_max: [f32; MAX_CHANNELS],
    sample_peak_max: [f32; MAX_CHANNELS],
    momentary_max: f64,
    short_term_max: f64,
    measured_blocks: u64,
    sample_rate: f32,
}

impl LoudnessMeter {
    pub fn new(sample_rate: f32, channels: usize) -> Self {
        let mut meter = Self {
            shelf: [Biquad64::default(); MAX_CHANNELS],
            highpass: [Biquad64::default(); MAX_CHANNELS],
            weights: channel_weights(2),
            channels: 2,
            subblock_len: 4800,
            subblock_pos: 0,
            subblock_sum: 0.0,
            subblocks: [0.0; SUBBLOCKS],
            subblock_idx: 0,
            subblock_count: 0,
            momentary_hist: Histogram::new(),
            short_term_hist: Histogram::new(),
            true_peak: TruePeak::new(),
            true_peak_max: [0.0; MAX_CHANNELS],
            sample_peak_max: [0.0; MAX_CHANNELS],
            momentary_max: f64::NEG_INFINITY,
            short_term_max: f64::NEG_INFINITY,
            measured_blocks: 0,
            sample_rate,
        };
        meter.configure(sample_rate, channels);
        meter
    }

    pub fn configure(&mut self, sample_rate: f32, channels: usize) {
        let sr = sample_rate as f64;
        self.sample_rate = sample_rate;
        self.channels = channels.clamp(1, MAX_CHANNELS);
        self.weights = channel_weights(self.channels);
        self.shelf = [Biquad64::k_shelf(sr); MAX_CHANNELS];
        self.highpass = [Biquad64::k_highpass(sr); MAX_CHANNELS];
        self.subblock_len = ((sr * 0.1).round() as usize).max(1);
        self.true_peak.clear();
        self.reset();
    }

    pub fn channels(&self) -> usize {
        self.channels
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
        self.true_peak_max = [0.0; MAX_CHANNELS];
        self.sample_peak_max = [0.0; MAX_CHANNELS];
        self.momentary_max = f64::NEG_INFINITY;
        self.short_term_max = f64::NEG_INFINITY;
        self.measured_blocks = 0;
    }

    pub fn short_term_distribution(&self) -> Vec<(f32, u32)> {
        self.short_term_hist.distribution()
    }

    /// Processes one frame. `accumulate` controls whether this audio counts towards integrated
    /// loudness, range and maxima (used to pause measurement while the transport is stopped).
    #[inline]
    pub fn process(&mut self, frame: &[f32], accumulate: bool, shared: &LoudnessShared) {
        let mut sum = 0.0;
        for (ch, &x) in frame.iter().enumerate().take(self.channels) {
            let y = self.highpass[ch].process(self.shelf[ch].process(x as f64));
            sum += self.weights[ch] * y * y;
            if accumulate {
                let tp = self.true_peak.process(ch, x);
                self.true_peak_max[ch] = self.true_peak_max[ch].max(tp);
                self.sample_peak_max[ch] = self.sample_peak_max[ch].max(x.abs());
            }
        }
        self.subblock_sum += sum;
        self.subblock_pos += 1;
        if self.subblock_pos >= self.subblock_len {
            self.finish_subblock(accumulate, shared);
        }
    }

    fn mean_of_last(&self, n: usize) -> f64 {
        let mut sum = 0.0;
        for k in 0..n {
            sum += self.subblocks[(self.subblock_idx + SUBBLOCKS - 1 - k) % SUBBLOCKS];
        }
        sum / n as f64
    }

    fn finish_subblock(&mut self, accumulate: bool, shared: &LoudnessShared) {
        self.subblocks[self.subblock_idx] = self.subblock_sum / self.subblock_len as f64;
        self.subblock_idx = (self.subblock_idx + 1) % SUBBLOCKS;
        self.subblock_count = (self.subblock_count + 1).min(SUBBLOCKS);
        self.subblock_pos = 0;
        self.subblock_sum = 0.0;

        let mut momentary = f64::NEG_INFINITY;
        let mut short_term = f64::NEG_INFINITY;
        if self.subblock_count >= 4 {
            let m = self.mean_of_last(4);
            momentary = energy_to_lufs(m);
            // Short-term is shown with a partial window during warm-up, but only full 3 s
            // windows count towards the loudness range.
            let s = self.mean_of_last(self.subblock_count);
            short_term = energy_to_lufs(s);
            if accumulate {
                self.momentary_hist.add(m);
                self.momentary_max = self.momentary_max.max(momentary);
                self.measured_blocks += 1;
                if self.subblock_count >= SUBBLOCKS {
                    self.short_term_hist.add(s);
                    self.short_term_max = self.short_term_max.max(short_term);
                }
            }
        }

        let integrated = self.momentary_hist.integrated();
        shared.momentary.store(momentary as f32, Ordering::Relaxed);
        shared.short_term.store(short_term as f32, Ordering::Relaxed);
        shared.integrated.store(integrated as f32, Ordering::Relaxed);
        shared.range.store(self.short_term_hist.range() as f32, Ordering::Relaxed);
        shared.momentary_max.store(self.momentary_max as f32, Ordering::Relaxed);
        shared.short_term_max.store(self.short_term_max as f32, Ordering::Relaxed);
        shared.measured_s.store(self.measured_blocks as f32 * 0.1, Ordering::Relaxed);
        for ch in 0..MAX_CHANNELS {
            let (tp, sp) = if ch < self.channels { (self.true_peak_max[ch], self.sample_peak_max[ch]) } else { (0.0, 0.0) };
            shared.true_peak[ch].store(crate::util::gain_to_db(tp).max(-200.0), Ordering::Relaxed);
            shared.sample_peak[ch].store(crate::util::gain_to_db(sp).max(-200.0), Ordering::Relaxed);
        }
        if accumulate {
            shared.log.push(LogEntry { momentary: momentary as f32, short_term: short_term as f32, integrated: integrated as f32 });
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
        channels: usize,
    ) {
        let amp = 10f32.powf(dbfs / 20.0);
        let n = (sample_rate * seconds) as usize;
        let mut frame = vec![0.0; channels];
        for i in 0..n {
            let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sample_rate).sin();
            frame.fill(0.0);
            frame[0] = x;
            if channels > 1 {
                frame[1] = x;
            }
            meter.process(&frame, true, shared);
        }
    }

    #[test]
    fn ebu_3341_stereo_sine_reads_minus_23() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let shared = LoudnessShared::new();
            let mut meter = LoudnessMeter::new(sr, 2);
            feed_sine(&mut meter, &shared, sr, 20.0, -23.0, 997.0, 2);
            let s = shared.snapshot(2);
            assert!((s.integrated + 23.0).abs() < 0.1, "integrated {} at {sr}", s.integrated);
            assert!((s.momentary + 23.0).abs() < 0.1, "momentary {} at {sr}", s.momentary);
            assert!((s.short_term + 23.0).abs() < 0.1, "short-term {} at {sr}", s.short_term);
        }
    }

    #[test]
    fn surround_front_pair_matches_stereo() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr, 6);
        feed_sine(&mut meter, &shared, sr, 10.0, -23.0, 997.0, 6);
        let i = shared.integrated.load(Ordering::Relaxed);
        assert!((i + 23.0).abs() < 0.1, "integrated {i}");
    }

    #[test]
    fn ebu_3342_loudness_range_is_10_lu() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr, 2);
        feed_sine(&mut meter, &shared, sr, 20.0, -20.0, 1000.0, 2);
        feed_sine(&mut meter, &shared, sr, 20.0, -30.0, 1000.0, 2);
        let lra = shared.range.load(Ordering::Relaxed);
        assert!((lra - 10.0).abs() < 1.0, "LRA {lra}");
    }

    #[test]
    fn true_peak_detects_intersample_peaks() {
        // A sine at fs/4 sampled 45 degrees off its peaks: sample peak is -3 dB, true peak 0 dB.
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(48_000.0, 2);
        for n in 0..48_000 {
            let phase = std::f32::consts::FRAC_PI_2 * (n % 4) as f32;
            let x = (phase + std::f32::consts::FRAC_PI_4).sin();
            meter.process(&[x, x], true, &shared);
        }
        let s = shared.snapshot(2);
        assert!((s.sample_peak + 3.01).abs() < 0.05, "sample peak {}", s.sample_peak);
        assert!(s.true_peak.abs() < 0.3, "true peak {}", s.true_peak);
    }

    #[test]
    fn reset_clears_integrated() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr, 2);
        feed_sine(&mut meter, &shared, sr, 5.0, -10.0, 1000.0, 2);
        meter.reset();
        feed_sine(&mut meter, &shared, sr, 5.0, -30.0, 1000.0, 2);
        let i = shared.integrated.load(Ordering::Relaxed);
        assert!((i + 30.0).abs() < 0.2, "integrated {i}");
    }

    #[test]
    fn paused_audio_does_not_count() {
        let sr = 48_000.0;
        let shared = LoudnessShared::new();
        let mut meter = LoudnessMeter::new(sr, 2);
        feed_sine(&mut meter, &shared, sr, 5.0, -30.0, 1000.0, 2);
        for i in 0..(sr as usize * 5) {
            let x = 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr).sin();
            meter.process(&[x, x], false, &shared);
        }
        let i = shared.integrated.load(Ordering::Relaxed);
        assert!((i + 30.0).abs() < 0.2, "integrated {i}");
        assert!(shared.log.written() > 40 && shared.log.written() < 52);
    }

    #[test]
    fn log_clear_invalidates_old_entries() {
        let log = LoudnessLog::new();
        for i in 0..500 {
            log.push(LogEntry { momentary: i as f32, short_term: i as f32 + 0.5, integrated: i as f32 + 1.0 });
        }
        assert_eq!(log.latest(3).len(), 3);
        assert_eq!(log.latest(3)[2].momentary, 499.0);
        log.clear();
        assert_eq!(log.written(), 0);
        assert_eq!(log.available(), 0);
        assert!(log.latest(10).is_empty());
        // Old ring slots must not reappear through index access.
        assert!(log.get(0).momentary.is_infinite());
        assert!(log.get(499).momentary.is_infinite());
        log.push(LogEntry { momentary: -20.0, short_term: -21.0, integrated: -22.0 });
        log.push(LogEntry { momentary: -23.0, short_term: -24.0, integrated: -25.0 });
        let latest = log.latest(LOG_CAPACITY);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest[0].momentary, -20.0);
        assert_eq!(latest[1].momentary, -23.0);
        assert!(log.get(2).momentary.is_infinite());
    }
}
