//! The audio-side half of every meter. An [`AudioTap`] runs inside the audio callback (plugin
//! `process()`, the standalone app's capture callback, or the network receiver). It meters
//! loudness, publishes levels and transport, streams frames to the GUI, and applies the
//! monitoring (listen / audition / normalize) controls to the plugin output.

use crate::dsp::loudness::{LoudnessMeter, LoudnessShared, MAX_CHANNELS};
use crate::dsp::{Biquad, FilterKind};
use crate::registry::PeerShared;
use crate::settings::ListenMode;
use crate::util::{db_to_gain, gain_to_db};
use atomic_float::{AtomicF32, AtomicF64};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Main left, main right, sidechain left, sidechain right.
pub type Frame = [f32; 4];

/// Frames buffered between the audio thread and the GUI. The GUI drains this every frame, so
/// this covers a few hundred milliseconds even at high sample rates.
pub const RING_CAPACITY: usize = 1 << 16;

pub const FLAG_PAUSE_WHEN_STOPPED: u32 = 1;
pub const FLAG_RESET_ON_PLAY: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TransportInfo {
    /// False when the source has no transport (the standalone app capturing system audio).
    pub available: bool,
    pub playing: bool,
    pub tempo: f64,
    pub beat_pos: Option<f64>,
    pub time_sig: (u32, u32),
}

pub struct TransportShared {
    pub available: AtomicBool,
    pub playing: AtomicBool,
    pub tempo: AtomicF64,
    pub has_beat: AtomicBool,
    /// Beat position at the end of the newest block.
    pub beat_end: AtomicF64,
    /// Number of frames pushed to the GUI ring at the end of the newest block.
    pub frames_end: AtomicU64,
    pub sig_num: AtomicU32,
    pub sig_den: AtomicU32,
}

impl Default for TransportShared {
    fn default() -> Self {
        Self {
            available: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            tempo: AtomicF64::new(120.0),
            has_beat: AtomicBool::new(false),
            beat_end: AtomicF64::new(0.0),
            frames_end: AtomicU64::new(0),
            sig_num: AtomicU32::new(4),
            sig_den: AtomicU32::new(4),
        }
    }
}

impl TransportShared {
    pub fn tempo(&self) -> f64 {
        let t = self.tempo.load(Ordering::Relaxed);
        if t.is_finite() && t > 1.0 {
            t
        } else {
            120.0
        }
    }

    /// Quarter-note beats per bar.
    pub fn beats_per_bar(&self) -> f64 {
        let num = self.sig_num.load(Ordering::Relaxed).max(1) as f64;
        let den = self.sig_den.load(Ordering::Relaxed).max(1) as f64;
        num * 4.0 / den
    }

    /// Beat position of the frame with absolute index `frame` (as counted by the GUI ring).
    pub fn beat_at(&self, frame: u64, sample_rate: f32) -> Option<f64> {
        if !self.has_beat.load(Ordering::Relaxed) {
            return None;
        }
        let end = self.frames_end.load(Ordering::Acquire);
        let beat_end = self.beat_end.load(Ordering::Relaxed);
        let beats_per_frame = self.tempo() / 60.0 / sample_rate.max(1.0) as f64;
        Some(beat_end - (end as f64 - frame as f64) * beats_per_frame)
    }
}

/// Smoothed per-channel levels computed on the audio thread (used for surround bars and OSC).
pub struct ChannelMeters {
    /// Decaying peak, dBFS.
    pub peak: [AtomicF32; MAX_CHANNELS],
    /// 300 ms RMS, dBFS.
    pub rms: [AtomicF32; MAX_CHANNELS],
    /// Stereo correlation of the main pair (-1..1).
    pub correlation: AtomicF32,
    /// True once any sample reached 0 dBFS since the last clear.
    pub clipped: [AtomicBool; MAX_CHANNELS],
}

impl Default for ChannelMeters {
    fn default() -> Self {
        Self {
            peak: std::array::from_fn(|_| AtomicF32::new(-200.0)),
            rms: std::array::from_fn(|_| AtomicF32::new(-200.0)),
            correlation: AtomicF32::new(0.0),
            clipped: std::array::from_fn(|_| AtomicBool::new(false)),
        }
    }
}

/// Output monitoring controls (plugin only). These change what you hear, so the GUI shows
/// them prominently and they are never restored from saved state.
pub struct MonitorShared {
    pub mode: AtomicU8,
    pub audition: AtomicBool,
    pub audition_freq: AtomicF32,
    pub audition_q: AtomicF32,
    pub gain_enabled: AtomicBool,
    pub gain_db: AtomicF32,
}

impl Default for MonitorShared {
    fn default() -> Self {
        Self {
            mode: AtomicU8::new(0),
            audition: AtomicBool::new(false),
            audition_freq: AtomicF32::new(1000.0),
            audition_q: AtomicF32::new(4.0),
            gain_enabled: AtomicBool::new(false),
            gain_db: AtomicF32::new(0.0),
        }
    }
}

impl MonitorShared {
    pub fn mode(&self) -> ListenMode {
        ListenMode::ALL
            .get(self.mode.load(Ordering::Relaxed) as usize)
            .copied()
            .unwrap_or(ListenMode::Stereo)
    }

    pub fn set_mode(&self, mode: ListenMode) {
        let i = ListenMode::ALL.iter().position(|&m| m == mode).unwrap_or(0);
        self.mode.store(i as u8, Ordering::Relaxed);
    }

    pub fn is_active(&self) -> bool {
        self.mode() != ListenMode::Stereo
            || self.audition.load(Ordering::Relaxed)
            || self.gain_enabled.load(Ordering::Relaxed)
    }
}

/// Everything the GUI side reads from a source.
pub struct SourceShared {
    pub sample_rate: AtomicF32,
    pub channels: AtomicUsize,
    pub has_sidechain: AtomicBool,
    pub frames: Mutex<rtrb::Consumer<Frame>>,
    pub loudness: LoudnessShared,
    pub meters: ChannelMeters,
    pub transport: TransportShared,
    pub monitor: MonitorShared,
    /// Gain applied to the analyzed signal only (not the output), dB.
    pub trim_db: AtomicF32,
    pub flags: AtomicU32,
    /// When false the tap skips GUI streaming to save CPU.
    pub gui_open: AtomicBool,
    pub dropped: AtomicU64,
    /// Number of `process` calls, used by the GUI to detect a stalled source.
    pub blocks: AtomicU64,
    pub clear_clips: AtomicBool,
}

impl SourceShared {
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate.load(Ordering::Relaxed).max(1.0)
    }

    pub fn channels(&self) -> usize {
        self.channels.load(Ordering::Relaxed).clamp(1, MAX_CHANNELS)
    }

    pub fn set_flag(&self, flag: u32, on: bool) {
        if on {
            self.flags.fetch_or(flag, Ordering::Relaxed);
        } else {
            self.flags.fetch_and(!flag, Ordering::Relaxed);
        }
    }
}

struct MonitorState {
    matrix: [f32; 4],
    wet: f32,
    gain: f32,
    bands: [[Biquad; 2]; MAX_CHANNELS],
    tuned: (f32, f32),
    sample_rate: f32,
}

impl MonitorState {
    fn new(sample_rate: f32) -> Self {
        Self {
            matrix: [1.0, 0.0, 0.0, 1.0],
            wet: 0.0,
            gain: 1.0,
            bands: [[Biquad::default(); 2]; MAX_CHANNELS],
            tuned: (0.0, 0.0),
            sample_rate,
        }
    }

    fn target_matrix(mode: ListenMode) -> [f32; 4] {
        // [l_from_l, l_from_r, r_from_l, r_from_r]
        match mode {
            ListenMode::Stereo => [1.0, 0.0, 0.0, 1.0],
            ListenMode::Mono => [0.5, 0.5, 0.5, 0.5],
            ListenMode::Side => [0.5, -0.5, 0.5, -0.5],
            ListenMode::Left => [1.0, 0.0, 1.0, 0.0],
            ListenMode::Right => [0.0, 1.0, 0.0, 1.0],
            ListenMode::Swap => [0.0, 1.0, 1.0, 0.0],
        }
    }
}

/// Lives on the audio thread.
pub struct AudioTap {
    shared: Arc<SourceShared>,
    producer: rtrb::Producer<Frame>,
    loudness: LoudnessMeter,
    peer: Option<Arc<PeerShared>>,
    net: Option<rtrb::Producer<[f32; 2]>>,
    monitor: MonitorState,
    peak: [f32; MAX_CHANNELS],
    mean_sq: [f32; MAX_CHANNELS],
    corr: [f32; 3],
    peak_decay: f32,
    rms_coeff: f32,
    transport: TransportInfo,
    was_playing: bool,
    pushed: u64,
    scratch: [f32; MAX_CHANNELS],
}

impl AudioTap {
    pub fn new(sample_rate: f32, channels: usize) -> (Self, Arc<SourceShared>) {
        let (producer, consumer) = rtrb::RingBuffer::new(RING_CAPACITY);
        let shared = Arc::new(SourceShared {
            sample_rate: AtomicF32::new(sample_rate),
            channels: AtomicUsize::new(channels),
            has_sidechain: AtomicBool::new(false),
            frames: Mutex::new(consumer),
            loudness: LoudnessShared::new(),
            meters: ChannelMeters::default(),
            transport: TransportShared::default(),
            monitor: MonitorShared::default(),
            trim_db: AtomicF32::new(0.0),
            flags: AtomicU32::new(0),
            gui_open: AtomicBool::new(true),
            dropped: AtomicU64::new(0),
            blocks: AtomicU64::new(0),
            clear_clips: AtomicBool::new(false),
        });
        let mut tap = Self {
            shared: shared.clone(),
            producer,
            loudness: LoudnessMeter::new(sample_rate, channels),
            peer: None,
            net: None,
            monitor: MonitorState::new(sample_rate),
            peak: [0.0; MAX_CHANNELS],
            mean_sq: [0.0; MAX_CHANNELS],
            corr: [0.0; 3],
            peak_decay: 1.0,
            rms_coeff: 0.0,
            transport: TransportInfo::default(),
            was_playing: false,
            pushed: 0,
            scratch: [0.0; MAX_CHANNELS],
        };
        tap.configure(sample_rate, channels);
        (tap, shared)
    }

    pub fn shared(&self) -> &Arc<SourceShared> {
        &self.shared
    }

    /// Not real-time safe in general (resets meters); call from `initialize()` or when the
    /// capture device changes.
    pub fn configure(&mut self, sample_rate: f32, channels: usize) {
        let channels = channels.clamp(1, MAX_CHANNELS);
        self.shared.sample_rate.store(sample_rate, Ordering::Relaxed);
        self.shared.channels.store(channels, Ordering::Relaxed);
        self.loudness.configure(sample_rate, channels);
        self.monitor = MonitorState::new(sample_rate);
        // 20 dB/s peak fall and a 300 ms RMS window.
        self.peak_decay = db_to_gain(-20.0 / sample_rate);
        self.rms_coeff = 1.0 - (-1.0 / (0.3 * sample_rate)).exp();
        if let Some(peer) = &self.peer {
            peer.sample_rate.store(sample_rate, Ordering::Relaxed);
        }
    }

    pub fn set_peer(&mut self, peer: Option<Arc<PeerShared>>) {
        if let Some(p) = &peer {
            p.sample_rate.store(self.shared.sample_rate(), Ordering::Relaxed);
        }
        self.peer = peer;
    }

    pub fn set_net(&mut self, net: Option<rtrb::Producer<[f32; 2]>>) {
        self.net = net;
    }

    /// Swaps the network producer and returns the old one, so the caller can hand it to another
    /// thread to drop (dropping can free the ring buffer, which the audio thread must not do).
    pub fn replace_net(&mut self, net: Option<rtrb::Producer<[f32; 2]>>) -> Option<rtrb::Producer<[f32; 2]>> {
        std::mem::replace(&mut self.net, net)
    }

    pub fn set_transport(&mut self, t: TransportInfo) {
        self.transport = t;
    }

    pub fn reset_loudness(&mut self) {
        self.loudness.reset();
        self.shared.loudness.log.clear();
        self.shared.loudness.resets.fetch_add(1, Ordering::Relaxed);
    }

    /// Meters one block. `main(ch, i)` and `aux(ch, i)` return samples; `aux_channels` may be 0.
    #[inline]
    pub fn process(
        &mut self,
        frames: usize,
        channels: usize,
        main: impl Fn(usize, usize) -> f32,
        aux_channels: usize,
        aux: impl Fn(usize, usize) -> f32,
    ) {
        let shared = &*self.shared;
        let channels = channels.clamp(1, self.loudness.channels().max(1)).min(MAX_CHANNELS);
        if shared.loudness.reset.swap(false, Ordering::AcqRel) {
            self.loudness.reset();
            shared.loudness.log.clear();
            shared.loudness.resets.fetch_add(1, Ordering::Relaxed);
        }
        if shared.clear_clips.swap(false, Ordering::Relaxed) {
            for c in &shared.meters.clipped {
                c.store(false, Ordering::Relaxed);
            }
        }
        let flags = shared.flags.load(Ordering::Relaxed);
        let t = self.transport;
        let playing = !t.available || t.playing;
        if t.available && t.playing && !self.was_playing && flags & FLAG_RESET_ON_PLAY != 0 {
            self.loudness.reset();
            shared.loudness.log.clear();
            shared.loudness.resets.fetch_add(1, Ordering::Relaxed);
        }
        self.was_playing = t.available && t.playing;
        let accumulate = playing || flags & FLAG_PAUSE_WHEN_STOPPED == 0;

        let trim = db_to_gain(shared.trim_db.load(Ordering::Relaxed));
        let gui_open = shared.gui_open.load(Ordering::Relaxed);
        shared.has_sidechain.store(aux_channels > 0, Ordering::Relaxed);
        let mut dropped = 0u64;

        for i in 0..frames {
            for ch in 0..channels {
                self.scratch[ch] = main(ch, i) * trim;
            }
            let f = &self.scratch[..channels];
            self.loudness.process(f, accumulate, &shared.loudness);
            for (ch, &x) in f.iter().enumerate() {
                let a = x.abs();
                self.peak[ch] = (self.peak[ch] * self.peak_decay).max(a);
                self.mean_sq[ch] += (x * x - self.mean_sq[ch]) * self.rms_coeff;
                if a >= 1.0 {
                    shared.meters.clipped[ch].store(true, Ordering::Relaxed);
                }
            }
            let (l, r) = downmix(f);
            self.corr[0] += (l * r - self.corr[0]) * self.rms_coeff;
            self.corr[1] += (l * l - self.corr[1]) * self.rms_coeff;
            self.corr[2] += (r * r - self.corr[2]) * self.rms_coeff;

            if let Some(peer) = &self.peer {
                peer.push(l, r);
            }
            if let Some(net) = &mut self.net {
                let _ = net.push([l, r]);
            }
            if gui_open {
                let (sl, sr) = match aux_channels {
                    0 => (0.0, 0.0),
                    1 => {
                        let x = aux(0, i) * trim;
                        (x, x)
                    }
                    _ => (aux(0, i) * trim, aux(1, i) * trim),
                };
                if self.producer.push([l, r, sl, sr]).is_ok() {
                    self.pushed += 1;
                } else {
                    // A full ring means the GUI stalled; dropping frames is fine for display.
                    dropped += 1;
                }
            }
        }

        for ch in 0..MAX_CHANNELS {
            let (p, r) = if ch < channels {
                (gain_to_db(self.peak[ch]), gain_to_db(self.mean_sq[ch].max(0.0).sqrt()))
            } else {
                (-200.0, -200.0)
            };
            shared.meters.peak[ch].store(p, Ordering::Relaxed);
            shared.meters.rms[ch].store(r, Ordering::Relaxed);
        }
        let denom = (self.corr[1] * self.corr[2]).sqrt();
        shared.meters.correlation.store(
            if denom > 1e-12 { (self.corr[0] / denom).clamp(-1.0, 1.0) } else { 0.0 },
            Ordering::Relaxed,
        );

        let tr = &shared.transport;
        tr.available.store(t.available, Ordering::Relaxed);
        tr.playing.store(t.playing, Ordering::Relaxed);
        tr.tempo.store(t.tempo, Ordering::Relaxed);
        tr.sig_num.store(t.time_sig.0.max(1), Ordering::Relaxed);
        tr.sig_den.store(t.time_sig.1.max(1), Ordering::Relaxed);
        match t.beat_pos {
            Some(b) => {
                let sr = shared.sample_rate() as f64;
                tr.beat_end.store(b + frames as f64 * t.tempo / 60.0 / sr, Ordering::Relaxed);
                tr.has_beat.store(true, Ordering::Relaxed);
            }
            None => tr.has_beat.store(false, Ordering::Relaxed),
        }
        tr.frames_end.store(self.pushed, Ordering::Release);
        if dropped > 0 {
            shared.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        shared.blocks.fetch_add(1, Ordering::Relaxed);
        if let Some(peer) = &self.peer {
            peer.touch();
        }
    }

    /// Applies listen mode, band audition and monitoring gain to the output in place.
    pub fn apply_monitor(&mut self, outputs: &mut [&mut [f32]]) {
        let m = &self.shared.monitor;
        let mode = m.mode();
        let audition = m.audition.load(Ordering::Relaxed);
        let gain_target = if m.gain_enabled.load(Ordering::Relaxed) {
            db_to_gain(m.gain_db.load(Ordering::Relaxed).clamp(-60.0, 24.0))
        } else {
            1.0
        };
        let st = &mut self.monitor;
        let target = MonitorState::target_matrix(mode);
        let wet_target = if audition { 1.0 } else { 0.0 };
        let idle = st.matrix == [1.0, 0.0, 0.0, 1.0] && target == st.matrix && st.wet == 0.0
            && !audition
            && (st.gain - 1.0).abs() < 1e-6
            && gain_target == 1.0;
        if idle || outputs.is_empty() {
            st.gain = 1.0;
            return;
        }
        let freq = m.audition_freq.load(Ordering::Relaxed).clamp(20.0, st.sample_rate * 0.45);
        let q = m.audition_q.load(Ordering::Relaxed).clamp(0.3, 30.0);
        if st.tuned != (freq, q) {
            let b = Biquad::new(FilterKind::Bandpass, freq, q, st.sample_rate);
            for ch in st.bands.iter_mut() {
                ch[0].retune(b);
                ch[1].retune(b);
            }
            st.tuned = (freq, q);
        }
        let coeff = 1.0 - (-1.0 / (0.02 * st.sample_rate)).exp();
        let n = outputs[0].len();
        let channels = outputs.len().min(MAX_CHANNELS);
        for i in 0..n {
            for k in 0..4 {
                st.matrix[k] += (target[k] - st.matrix[k]) * coeff;
            }
            st.wet += (wet_target - st.wet) * coeff;
            st.gain += (gain_target - st.gain) * coeff;
            if channels >= 2 {
                let l = outputs[0][i];
                let r = outputs[1][i];
                outputs[0][i] = st.matrix[0] * l + st.matrix[1] * r;
                outputs[1][i] = st.matrix[2] * l + st.matrix[3] * r;
            }
            for ch in 0..channels {
                let x = outputs[ch][i];
                let y = if st.wet > 1e-4 {
                    let a = st.bands[ch][0].process(x);
                    let b = st.bands[ch][1].process(a);
                    x + (b - x) * st.wet
                } else {
                    x
                };
                outputs[ch][i] = y * st.gain;
            }
        }
        if !audition && st.wet < 1e-4 {
            st.wet = 0.0;
            for ch in st.bands.iter_mut() {
                ch[0].reset();
                ch[1].reset();
            }
        }
        if (st.gain - gain_target).abs() < 1e-5 {
            st.gain = gain_target;
        }
        for k in 0..4 {
            if (st.matrix[k] - target[k]).abs() < 1e-5 {
                st.matrix[k] = target[k];
            }
        }
    }
}

/// Stereo downmix used for every display (ITU coefficients for surround layouts).
#[inline]
pub fn downmix(f: &[f32]) -> (f32, f32) {
    const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match f.len() {
        0 => (0.0, 0.0),
        1 => (f[0], f[0]),
        2 => (f[0], f[1]),
        3 => (f[0] + K * f[2], f[1] + K * f[2]),
        4 => (f[0] + K * f[2], f[1] + K * f[3]),
        5 => (f[0] + K * f[2] + K * f[3], f[1] + K * f[2] + K * f[4]),
        6 => (f[0] + K * f[2] + K * f[4], f[1] + K * f[2] + K * f[5]),
        7 => (f[0] + K * f[2] + K * f[4] + 0.5 * f[6], f[1] + K * f[2] + K * f[5] + 0.5 * f[6]),
        _ => (
            f[0] + K * f[2] + K * f[4] + K * f[6],
            f[1] + K * f[2] + K * f[5] + K * f[7],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_reach_gui_ring() {
        let (mut tap, shared) = AudioTap::new(48_000.0, 2);
        tap.process(100, 2, |ch, i| if ch == 0 { i as f32 * 0.01 } else { -0.5 }, 0, |_, _| 0.0);
        let mut c = shared.frames.lock().unwrap();
        assert_eq!(c.slots(), 100);
        let f = c.pop().unwrap();
        assert_eq!(f, [0.0, -0.5, 0.0, 0.0]);
    }

    #[test]
    fn mono_listen_sums_channels() {
        let (mut tap, shared) = AudioTap::new(48_000.0, 2);
        shared.monitor.set_mode(ListenMode::Mono);
        let mut l = vec![1.0f32; 48_000];
        let mut r = vec![0.0f32; 48_000];
        {
            let mut outs: [&mut [f32]; 2] = [&mut l, &mut r];
            tap.apply_monitor(&mut outs);
        }
        assert!((l[47_999] - 0.5).abs() < 1e-3 && (r[47_999] - 0.5).abs() < 1e-3);
    }
}
