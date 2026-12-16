use super::{History, PeerView};
use crate::dsp::{slope_curve, smooth_octaves, MultiFft, GRID_N};
use crate::settings::{Signal, SpectrumSettings};
use crate::util::{db_to_power, power_to_db, smooth_coeff, SILENCE_DB};

/// Ballistics state for one displayed curve.
#[derive(Default)]
pub struct CurveState {
    pub live: Vec<f32>,
    pub peak: Vec<f32>,
    /// Long-term average power.
    avg_power: Vec<f32>,
    pub average: Vec<f32>,
    avg_count: u64,
}

impl CurveState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, new: &[f32], s: &SpectrumSettings, dt: f32) {
        if self.live.len() != GRID_N {
            self.live = new.to_vec();
            self.peak = new.to_vec();
            self.avg_power = new.iter().map(|&d| db_to_power(d)).collect();
            self.average = new.to_vec();
            self.avg_count = 1;
            return;
        }
        let rise = if s.attack_ms <= 0.0 { 1.0 } else { smooth_coeff(dt, s.attack_ms / 1000.0) };
        let fall = s.release_db_s.max(0.0) * dt;
        let peak_fall = s.peak_release_db_s.max(0.0) * dt;
        for i in 0..GRID_N {
            let n = new[i];
            let c = &mut self.live[i];
            *c = if n > *c {
                *c + (n - *c) * rise
            } else if s.release_db_s <= 0.0 {
                n
            } else {
                (*c - fall).max(n)
            };
            let p = &mut self.peak[i];
            *p = if *c > *p { *c } else { (*p - peak_fall).max(*c) };
        }
        if s.average {
            self.avg_count += 1;
            // Exponential average; `average_s` <= 0 means an infinite (cumulative) average.
            let a = if s.average_s > 0.0 {
                smooth_coeff(dt, s.average_s).max(1.0 / self.avg_count as f32)
            } else {
                1.0 / self.avg_count as f32
            };
            for i in 0..GRID_N {
                let p = &mut self.avg_power[i];
                *p += (db_to_power(new[i]) - *p) * a;
                self.average[i] = power_to_db(*p);
            }
        }
    }
}

pub struct OverlayCurve {
    pub name: String,
    pub color: egui::Color32,
    pub state: CurveState,
    pub id: u64,
}

pub struct SpectrumAnalyzer {
    fft: MultiFft,
    peer_fft: MultiFft,
    raw: Vec<f32>,
    slope: Vec<f32>,
    slope_key: f32,
    smooth_scratch: Vec<f64>,
    signals: Vec<Signal>,
    pub curves: Vec<CurveState>,
    pub side: CurveState,
    pub sidechain: Option<CurveState>,
    pub peers: Vec<OverlayCurve>,
    pub sample_rate: f32,
    peer_buf: Vec<[f32; 2]>,
    config: (usize, bool, crate::dsp::WindowKind),
}

impl SpectrumAnalyzer {
    pub fn new() -> Self {
        let w = crate::dsp::WindowKind::Hann;
        Self {
            fft: MultiFft::new(8192, true, w),
            peer_fft: MultiFft::new(4096, false, w),
            raw: vec![SILENCE_DB; GRID_N],
            slope: slope_curve(4.5),
            slope_key: 4.5,
            smooth_scratch: Vec::new(),
            signals: Vec::new(),
            curves: Vec::new(),
            side: CurveState::default(),
            sidechain: None,
            peers: Vec::new(),
            sample_rate: 48_000.0,
            peer_buf: Vec::new(),
            config: (8192, true, w),
        }
    }

    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }

    pub fn fft_size(&self) -> usize {
        self.fft.size
    }

    pub fn reset_peaks(&mut self) {
        for c in self.curves.iter_mut() {
            c.peak = c.live.clone();
        }
    }

    pub fn reset_average(&mut self) {
        for c in self.curves.iter_mut() {
            c.avg_power.clear();
            c.average.clear();
            c.avg_count = 0;
            c.live.clear();
        }
    }

    fn post(&mut self, s: &SpectrumSettings) {
        for (r, sl) in self.raw.iter_mut().zip(self.slope.iter()) {
            if *r > SILENCE_DB + 1.0 {
                *r += sl;
            }
        }
        if s.smoothing > 0.0 {
            smooth_octaves(&mut self.raw, s.smoothing, &mut self.smooth_scratch);
        }
    }

    pub fn update(
        &mut self,
        h: &History,
        s: &SpectrumSettings,
        sr: f32,
        dt: f32,
        sidechain: bool,
        peers: &[&PeerView],
    ) {
        self.sample_rate = sr;
        let cfg = (s.fft_size, s.multi_resolution, s.window);
        if self.config != cfg {
            self.config = cfg;
            self.fft = MultiFft::new(s.fft_size, s.multi_resolution, s.window);
            self.peer_fft = MultiFft::new(s.fft_size.min(8192), false, s.window);
            for c in self.curves.iter_mut() {
                c.reset();
            }
        }
        if self.slope_key != s.slope {
            self.slope_key = s.slope;
            self.slope = slope_curve(s.slope);
        }
        let signals = s.channels.signals();
        if self.signals != signals {
            self.signals = signals.to_vec();
            self.curves.clear();
        }
        self.curves.resize_with(signals.len(), CurveState::default);

        for (ci, &sig) in signals.iter().enumerate() {
            self.fft.analyze(|n| h.signal(sig, n, 0), sr, &mut self.raw);
            self.post(s);
            let raw = std::mem::take(&mut self.raw);
            self.curves[ci].update(&raw, s, dt);
            self.raw = raw;
        }
        if s.width_overlay && !signals.contains(&Signal::Side) {
            self.fft.analyze(|n| h.signal(Signal::Side, n, 0), sr, &mut self.raw);
            self.post(s);
            let raw = std::mem::take(&mut self.raw);
            self.side.update(&raw, s, dt);
            self.raw = raw;
        }
        if sidechain {
            let sig = signals.first().copied().unwrap_or(Signal::Mid);
            self.fft.analyze(|n| h.aux_signal(sig, n, 0), sr, &mut self.raw);
            self.post(s);
            let raw = std::mem::take(&mut self.raw);
            self.sidechain.get_or_insert_with(CurveState::default).update(&raw, s, dt);
            self.raw = raw;
        } else {
            self.sidechain = None;
        }

        self.peers.retain(|o| peers.iter().any(|p| p.peer.id == o.id));
        for p in peers {
            let psr = p.peer.sample_rate.load(std::sync::atomic::Ordering::Relaxed).max(1.0);
            let n = self.peer_fft.size;
            p.peer.read_latest(n, &mut self.peer_buf);
            let buf = &self.peer_buf;
            let sig = signals.first().copied().unwrap_or(Signal::Mid);
            self.peer_fft
                .analyze(|k| buf[buf.len().saturating_sub(k)..].iter().map(move |f| sig.sample(*f)), psr, &mut self.raw);
            self.post(s);
            let raw = std::mem::take(&mut self.raw);
            let idx = match self.peers.iter().position(|o| o.id == p.peer.id) {
                Some(i) => i,
                None => {
                    self.peers.push(OverlayCurve {
                        name: p.name.clone(),
                        color: p.color,
                        state: CurveState::default(),
                        id: p.peer.id,
                    });
                    self.peers.len() - 1
                }
            };
            let o = &mut self.peers[idx];
            o.name.clone_from(&p.name);
            o.color = p.color;
            o.state.update(&raw, s, dt);
            self.raw = raw;
        }
    }

    /// Strongest peak of the first curve within a range: (frequency, dB).
    pub fn top_peak(&self, min_hz: f32, max_hz: f32) -> Option<(f32, f32)> {
        let c = &self.curves.first()?.live;
        if c.len() != GRID_N {
            return None;
        }
        let a = crate::dsp::grid_pos(min_hz).max(1.0) as usize;
        let b = (crate::dsp::grid_pos(max_hz) as usize).min(GRID_N - 2);
        let mut best: Option<(usize, f32)> = None;
        for i in a..b {
            if c[i] >= c[i - 1] && c[i] >= c[i + 1] && best.map(|b| c[i] > b.1).unwrap_or(true) {
                best = Some((i, c[i]));
            }
        }
        let (i, v) = best?;
        // Parabolic refinement on the log grid.
        let (y0, y1, y2) = (c[i - 1], c[i], c[i + 1]);
        let d = y0 - 2.0 * y1 + y2;
        let shift = if d.abs() > 1e-6 { (0.5 * (y0 - y2) / d).clamp(-0.5, 0.5) } else { 0.0 };
        Some((crate::dsp::grid_freq(i as f32 + shift), v))
    }
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
