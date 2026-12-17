use super::History;
use crate::dsp::{grid_sample, slope_curve, MultiFft, GRID_N};

use crate::settings::{Signal, SpecChannel, SpectrogramSettings};
use crate::util::SILENCE_DB;

pub const SG_COLS: usize = 768;
pub const SG_ROWS: usize = 512;

pub struct SpectrogramAnalyzer {
    fft: MultiFft,
    grid: Vec<f32>,
    slope: (f32, Vec<f32>),
    /// Stored analysis columns (grid dB), one or two signals.
    cols: [Vec<f32>; 2],
    pub col_frame: Vec<u64>,
    pub write: usize,
    pub filled: usize,
    pending: f64,
    generation: u64,
    produced: u64,
    config: (usize, bool),
    pub hop_s: f32,
    pub sample_rate: f32,
}

impl SpectrogramAnalyzer {
    pub fn new() -> Self {
        Self {
            fft: MultiFft::new(4096, true, crate::dsp::WindowKind::Hann),
            grid: vec![SILENCE_DB; GRID_N],
            slope: (f32::NAN, Vec::new()),
            cols: [vec![SILENCE_DB; SG_COLS * GRID_N], Vec::new()],
            col_frame: vec![0; SG_COLS],
            write: 0,
            filled: 0,
            pending: 0.0,
            generation: 0,
            produced: 0,
            config: (0, false),
            hop_s: 0.01,
            sample_rate: 48_000.0,
        }
    }

    pub fn clear(&mut self) {
        for c in self.cols.iter_mut() {
            c.fill(SILENCE_DB);
        }
        self.filled = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Incremented whenever the stored columns are cleared, so renderers can refresh.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Total number of columns produced since creation.
    pub fn produced(&self) -> u64 {
        self.produced
    }

    /// Raw grid (dB) values of one stored column for signal `which`; empty when unused.
    pub fn column_db(&self, col: usize, which: usize) -> &[f32] {
        match self.cols.get(which) {
            Some(c) if col < SG_COLS && !c.is_empty() => &c[col * GRID_N..(col + 1) * GRID_N],
            _ => &[],
        }
    }

    fn signals(ch: SpecChannel) -> &'static [Signal] {
        match ch {
            SpecChannel::Mid => &[Signal::Mid],
            SpecChannel::Side => &[Signal::Side],
            SpecChannel::Left => &[Signal::Left],
            SpecChannel::Right => &[Signal::Right],
            SpecChannel::MidSide => &[Signal::Mid, Signal::Side],
        }
    }

    /// dB value `cols_ago` columns before the newest, at frequency `f` (signal 0 or 1).
    pub fn value_at(&self, cols_ago: usize, f: f32, which: usize) -> Option<f32> {
        if cols_ago >= self.filled {
            return None;
        }
        let col = (self.write + SG_COLS - 1 - cols_ago) % SG_COLS;
        let c = self.column_db(col, which);
        if c.is_empty() {
            return None;
        }
        Some(grid_sample(c, f))
    }

    pub fn update(&mut self, h: &History, new_frames: usize, s: &SpectrogramSettings, sr: f32) {
        self.sample_rate = sr;
        if self.config != (s.fft_size, s.multi_resolution) {
            self.config = (s.fft_size, s.multi_resolution);
            self.fft = MultiFft::new(s.fft_size, s.multi_resolution, crate::dsp::WindowKind::Hann);
        }
        if self.slope.0 != s.slope {
            self.slope = (s.slope, slope_curve(s.slope));
        }
        let signals = Self::signals(s.channel);
        if signals.len() == 2 && self.cols[1].is_empty() {
            self.cols[1] = vec![SILENCE_DB; SG_COLS * GRID_N];
        }
        let hop = (sr as f64 * s.time_span_s.max(0.5) as f64 / SG_COLS as f64).max(16.0);
        self.hop_s = (hop / sr as f64) as f32;
        self.pending = (self.pending + new_frames as f64).min(hop * SG_COLS as f64);
        while self.pending >= hop {
            self.pending -= hop;
            let offset = self.pending as usize;
            let col = self.write;
            for (wi, &sig) in signals.iter().enumerate() {
                self.fft.analyze(|n| h.signal(sig, n, offset), sr, &mut self.grid);
                for (g, sl) in self.grid.iter_mut().zip(self.slope.1.iter()) {
                    if *g > SILENCE_DB + 1.0 {
                        *g += sl;
                    }
                }
                self.cols[wi][col * GRID_N..(col + 1) * GRID_N].copy_from_slice(&self.grid);
            }
            self.col_frame[col] = h.total.saturating_sub(offset as u64);
            self.write = (self.write + 1) % SG_COLS;
            self.filled = (self.filled + 1).min(SG_COLS);
            self.produced = self.produced.wrapping_add(1);
        }
    }
}

impl Default for SpectrogramAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::History;

    fn tone_history(frames: usize) -> History {
        let mut h = History::new();
        for i in 0..frames {
            let x = (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin() * 0.5;
            h.push([x, x, 0.0, 0.0]);
        }
        h
    }

    #[test]
    fn produces_columns_and_reports_progress_and_generation() {
        let h = tone_history(4096);
        let mut an = SpectrogramAnalyzer::new();
        let s = SpectrogramSettings::default();
        assert_eq!(an.produced(), 0);
        assert_eq!(an.generation(), 0);
        assert_eq!(an.filled, 0);

        // Default time span 8 s over 768 columns at 48 kHz = 500 sample hop.
        an.update(&h, 4096, &s, 48_000.0);
        assert_eq!(an.produced(), 8);
        assert_eq!(an.filled, 8);
        assert_eq!(an.column_db(0, 0).len(), GRID_N);
        assert!(an.column_db(0, 1).is_empty());
        assert!(an.column_db(SG_COLS, 0).is_empty());
        assert!(an.column_db(0, 2).is_empty());
        assert!(an.value_at(0, 1000.0, 0).is_some());
        assert!(an.value_at(7, 1000.0, 0).is_some());
        assert!(an.value_at(8, 1000.0, 0).is_none());

        let gen = an.generation();
        an.clear();
        assert_eq!(an.generation(), gen + 1);
        assert_eq!(an.filled, 0);
        assert_eq!(an.produced(), 8);
        assert!(an.column_db(0, 0).iter().all(|&v| v == SILENCE_DB));
        assert!(an.value_at(0, 1000.0, 0).is_none());
    }

    #[test]
    fn midside_populates_the_second_signal() {
        let h = tone_history(2048);
        let mut an = SpectrogramAnalyzer::new();
        let s = SpectrogramSettings { channel: SpecChannel::MidSide, ..Default::default() };
        an.update(&h, 2048, &s, 48_000.0);
        assert!(an.produced() >= 4);
        assert_eq!(an.column_db(0, 0).len(), GRID_N);
        assert_eq!(an.column_db(0, 1).len(), GRID_N);
        // Mid signal carries the tone, side is silent.
        assert!(an.value_at(0, 1000.0, 0).unwrap() > -80.0);
        assert!(an.value_at(0, 1000.0, 1).unwrap() < -80.0);
    }
}
