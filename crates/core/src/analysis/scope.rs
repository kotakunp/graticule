use super::{History, PeerView, Pitch};
use crate::settings::{ScopeSettings, Signal, Trigger};
use crate::tap::TransportShared;
use std::collections::VecDeque;

pub const SCOPE_POINTS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TraceKind {
    Main(Signal),
    Sidechain,
    Peer(u64),
}

#[derive(Clone, Debug)]
pub struct Trace {
    pub kind: TraceKind,
    pub label: String,
    pub color: Option<egui::Color32>,
    /// (min, max) per point; equal unless the window is wider than the point count.
    pub points: Vec<[f32; 2]>,
}

pub struct ScopeAnalyzer {
    pub traces: Vec<Trace>,
    pub persistence: VecDeque<Vec<[f32; 2]>>,
    pub window_s: f32,
    pub envelope: bool,
    pub triggered: bool,
    pub playhead: Option<f32>,
    pub beat_mode: bool,
    pub gain: f32,
    positions: Vec<f64>,
    peer_buf: Vec<[f32; 2]>,
    smooth: Vec<f32>,
}

impl ScopeAnalyzer {
    pub fn new() -> Self {
        Self {
            traces: Vec::new(),
            persistence: VecDeque::new(),
            window_s: 0.025,
            envelope: false,
            triggered: false,
            playhead: None,
            beat_mode: false,
            gain: 1.0,
            positions: Vec::new(),
            peer_buf: Vec::new(),
            smooth: Vec::new(),
        }
    }

    /// Finds a rising zero crossing between `from` and `to` frames ago (searching from `from`),
    /// returning a fractional frames-ago position.
    fn find_crossing(&mut self, h: &History, sig: Signal, from: usize, to: usize, smooth: usize) -> Option<f64> {
        let len = to.saturating_sub(from) + 2;
        let k = smooth.max(1);
        // Moving average to ignore harmonics and noise around the crossing.
        self.smooth.clear();
        let mut acc = 0.0f32;
        let raw: Vec<f32> = (0..len + k).map(|i| sig.sample(h.at(from + i))).collect();
        for i in 0..len + k {
            acc += raw[i];
            if i >= k {
                acc -= raw[i - k];
            }
            if i + 1 >= k {
                self.smooth.push(acc / k as f32);
            }
        }
        // smooth[j] approximates the signal around frames-ago (from + j + k/2).
        let half = k as f64 / 2.0;
        for j in 1..self.smooth.len() {
            let newer = self.smooth[j - 1];
            let older = self.smooth[j];
            if older <= 0.0 && newer > 0.0 {
                let t = older / (older - newer);
                return Some(from as f64 + j as f64 - t as f64 + half - 0.5);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        h: &History,
        s: &ScopeSettings,
        sr: f32,
        transport: &TransportShared,
        pitch: &Pitch,
        sidechain: bool,
        peers: &[&PeerView],
    ) {
        let primary = s.channels.primary();
        let mut left_ago: f64;
        let mut span: f64;
        self.triggered = false;
        self.playhead = None;
        self.beat_mode = false;
        self.positions.clear();

        let newest = h.total.saturating_sub(1);
        let beat_now = if s.trigger == Trigger::Beat { transport.beat_at(newest, sr) } else { None };
        if let Some(b_now) = beat_now {
            self.beat_mode = true;
            let beats = s.beats.max(0.0625) as f64;
            let fpb = 60.0 / transport.tempo() * sr as f64;
            let seg_start = (b_now / beats).floor() * beats;
            span = beats * fpb;
            self.playhead = Some(((b_now - seg_start) / beats) as f32);
            for i in 0..SCOPE_POINTS {
                let bp = seg_start + beats * i as f64 / SCOPE_POINTS as f64;
                let mut ago = (b_now - bp) * fpb;
                if ago < 0.0 {
                    ago += span;
                }
                self.positions.push(ago);
            }
            self.triggered = true;
        } else {
            span = (s.window_ms.max(0.5) / 1000.0 * sr) as f64;
            if s.trigger == Trigger::Beat {
                // No transport: one beat at 120 BPM.
                span = s.beats.max(0.0625) as f64 * 0.5 * sr as f64;
            }
            left_ago = span;
            match s.trigger {
                Trigger::Pitch => {
                    if let Some(f) = pitch.freq {
                        let period = sr as f64 / f as f64;
                        span = period * s.cycles.max(1) as f64;
                        let from = span.ceil() as usize;
                        let to = from + (2.0 * period).ceil() as usize;
                        if let Some(c) = self.find_crossing(h, primary, from, to, (period / 8.0) as usize) {
                            left_ago = c;
                            self.triggered = true;
                        } else {
                            left_ago = span;
                        }
                    } else if let Some(c) = {
                        let from = span as usize;
                        self.find_crossing(h, primary, from, from + span as usize, 1)
                    } {
                        left_ago = c;
                    }
                }
                Trigger::ZeroCrossing => {
                    let from = span.ceil() as usize;
                    let search = (span as usize).clamp(64, (sr * 0.05) as usize);
                    if let Some(c) = self.find_crossing(h, primary, from, from + search, 1) {
                        left_ago = c;
                        self.triggered = true;
                    }
                }
                _ => {}
            }
            for i in 0..SCOPE_POINTS {
                self.positions.push(left_ago - span * i as f64 / (SCOPE_POINTS - 1) as f64);
            }
        }
        self.window_s = (span / sr as f64) as f32;
        self.envelope = span > SCOPE_POINTS as f64 * 1.5;

        let positions = std::mem::take(&mut self.positions);
        let mut traces = Vec::new();
        for &sig in s.channels.signals() {
            traces.push(Trace {
                kind: TraceKind::Main(sig),
                label: sig.label().to_owned(),
                color: None,
                points: sample_trace(&positions, self.envelope, |k| sig.sample(h.at(k))),
            });
        }
        let offset = (s.layer_offset_ms / 1000.0 * sr) as f64;
        let shifted: Vec<f64> = positions.iter().map(|p| (p + offset).max(0.0)).collect();
        if sidechain {
            traces.push(Trace {
                kind: TraceKind::Sidechain,
                label: "Sidechain".into(),
                color: None,
                points: sample_trace(&shifted, self.envelope, |k| primary.sample(h.aux_at(k))),
            });
        }
        for p in peers {
            let need = shifted.iter().fold(0.0f64, |m, &v| m.max(v)) as usize + 4;
            p.peer.read_latest(need, &mut self.peer_buf);
            let buf = &self.peer_buf;
            let len = buf.len();
            traces.push(Trace {
                kind: TraceKind::Peer(p.peer.id),
                label: p.name.clone(),
                color: Some(p.color),
                points: sample_trace(&shifted, self.envelope, |k| {
                    if k < len {
                        primary.sample(buf[len - 1 - k])
                    } else {
                        0.0
                    }
                }),
            });
        }
        self.positions = positions;

        if s.persistence > 0 {
            if let Some(old) = self.traces.first() {
                if matches!(old.kind, TraceKind::Main(_)) {
                    self.persistence.push_front(old.points.clone());
                }
            }
            while self.persistence.len() > s.persistence as usize {
                self.persistence.pop_back();
            }
        } else {
            self.persistence.clear();
        }
        self.traces = traces;

        let target = if s.auto_gain {
            let peak = self
                .traces
                .iter()
                .filter(|t| matches!(t.kind, TraceKind::Main(_)))
                .flat_map(|t| t.points.iter())
                .fold(0.0f32, |m, p| m.max(p[0].abs()).max(p[1].abs()));
            (0.9 / peak.max(1e-4)).clamp(0.25, 64.0)
        } else {
            crate::util::db_to_gain(s.gain_db)
        };
        let k = if target < self.gain { 0.5 } else { 0.05 };
        self.gain += (target - self.gain) * k;
    }
}

impl Default for ScopeAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

fn sample_trace(positions: &[f64], envelope: bool, get: impl Fn(usize) -> f32) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(positions.len());
    if envelope {
        for (i, &p) in positions.iter().enumerate() {
            let next = positions.get(i + 1).copied().unwrap_or(p - (p - positions[i.saturating_sub(1)]).abs());
            let (a, b) = if p > next { (next, p) } else { (p, next) };
            let (a, b) = (a.max(0.0) as usize, (b.max(0.0) as usize).max(a.max(0.0) as usize));
            // Large jumps happen at the beat-sync wrap; just sample one point there.
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            if b - a > 1 << 14 {
                let v = get(a);
                lo = v;
                hi = v;
            } else {
                for k in a..=b {
                    let v = get(k);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            out.push([lo, hi]);
        }
    } else {
        for &p in positions {
            let p = p.max(0.0);
            let i = p.floor() as usize;
            let t = (p - i as f64) as f32;
            // Catmull-Rom between the samples (frames-ago axis, so i+1 is older).
            let y0 = get(i.saturating_sub(1));
            let y1 = get(i);
            let y2 = get(i + 1);
            let y3 = get(i + 2);
            let t2 = t * t;
            let t3 = t2 * t;
            let v = 0.5
                * ((2.0 * y1)
                    + (-y0 + y2) * t
                    + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t2
                    + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t3);
            out.push([v, v]);
        }
    }
    out
}
