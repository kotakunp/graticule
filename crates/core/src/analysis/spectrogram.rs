use super::History;
use crate::dsp::{grid_band_max, slope_curve, MultiFft, GRID_N};
use crate::settings::{Orientation, Signal, SpecChannel, SpectrogramSettings};
use crate::util::{FreqAxis, SILENCE_DB};
use egui::{Color32, ColorImage, TextureHandle, TextureOptions};

pub const SG_COLS: usize = 768;
pub const SG_ROWS: usize = 512;

#[derive(Clone, PartialEq)]
struct RenderKey {
    channel: SpecChannel,
    orientation: Orientation,
    scale: crate::settings::FreqScale,
    min_freq: f32,
    max_freq: f32,
    min_db: f32,
    max_db: f32,
    map: crate::theme::ColorMap,
}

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
    pub texture: Option<TextureHandle>,
    key: Option<RenderKey>,
    lut: Vec<Color32>,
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
            texture: None,
            key: None,
            lut: Vec::new(),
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
        self.key = None;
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
        let c = self.cols.get(which)?;
        if c.is_empty() {
            return None;
        }
        Some(crate::dsp::grid_sample(&c[col * GRID_N..(col + 1) * GRID_N], f))
    }

    fn render_col(&self, col: usize, key: &RenderKey, out: &mut [Color32]) {
        let axis = FreqAxis::new(key.scale, key.min_freq, key.max_freq);
        let range = (key.max_db - key.min_db).max(1.0);
        let two = key.channel == SpecChannel::MidSide;
        let rows_per = if two { SG_ROWS / 2 } else { SG_ROWS };
        for (k, px) in out.iter_mut().enumerate().take(SG_ROWS) {
            // Row 0 is the lowest frequency; MidSide puts mid in the first half.
            let (which, r) = if two { (k / rows_per, k % rows_per) } else { (0, k) };
            let c = &self.cols[which];
            let v = if c.is_empty() {
                SILENCE_DB
            } else {
                let g = &c[col * GRID_N..(col + 1) * GRID_N];
                let t0 = r as f32 / rows_per as f32;
                let t1 = (r + 1) as f32 / rows_per as f32;
                grid_band_max(g, axis.from_t(t0), axis.from_t(t1))
            };
            let t = ((v - key.min_db) / range).clamp(0.0, 1.0);
            *px = self.lut[(t * 255.0) as usize];
        }
    }

    fn column_image(&self, col: usize, key: &RenderKey) -> ColorImage {
        let mut px = vec![Color32::BLACK; SG_ROWS];
        self.render_col(col, key, &mut px);
        match key.orientation {
            // Texture row 0 is the top, so flip to put low frequencies at the bottom.
            Orientation::Horizontal => {
                px.reverse();
                ColorImage { size: [1, SG_ROWS], pixels: px }
            }
            Orientation::Vertical => ColorImage { size: [SG_ROWS, 1], pixels: px },
        }
    }

    fn full_image(&self, key: &RenderKey) -> ColorImage {
        let mut col_px = vec![Color32::BLACK; SG_ROWS];
        match key.orientation {
            Orientation::Horizontal => {
                let mut img = ColorImage::new([SG_COLS, SG_ROWS], self.lut[0]);
                for col in 0..SG_COLS {
                    self.render_col(col, key, &mut col_px);
                    for (r, &c) in col_px.iter().enumerate() {
                        img.pixels[(SG_ROWS - 1 - r) * SG_COLS + col] = c;
                    }
                }
                img
            }
            Orientation::Vertical => {
                let mut img = ColorImage::new([SG_ROWS, SG_COLS], self.lut[0]);
                for col in 0..SG_COLS {
                    self.render_col(col, key, &mut col_px);
                    img.pixels[col * SG_ROWS..(col + 1) * SG_ROWS].copy_from_slice(&col_px);
                }
                img
            }
        }
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        h: &History,
        new_frames: usize,
        s: &SpectrogramSettings,
        sr: f32,
    ) {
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
        let key = RenderKey {
            channel: s.channel,
            orientation: s.orientation,
            scale: s.freq_scale,
            min_freq: s.min_freq,
            max_freq: s.max_freq,
            min_db: s.min_db,
            max_db: s.max_db,
            map: s.color_map.clone(),
        };
        let orientation_changed = self.key.as_ref().map(|k| k.orientation != key.orientation).unwrap_or(true);
        if self.key.as_ref() != Some(&key) {
            self.lut = key.map.lut();
            let img = self.full_image(&key);
            match &mut self.texture {
                Some(t) if !orientation_changed => t.set(img, TextureOptions::LINEAR),
                _ => self.texture = Some(ctx.load_texture("graticule-spectrogram", img, TextureOptions::LINEAR)),
            }
            self.key = Some(key.clone());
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
            let img = self.column_image(col, &key);
            if let Some(t) = &mut self.texture {
                let pos = match key.orientation {
                    Orientation::Horizontal => [col, 0],
                    Orientation::Vertical => [0, col],
                };
                t.set_partial(pos, img, TextureOptions::LINEAR);
            }
            self.write = (self.write + 1) % SG_COLS;
            self.filled = (self.filled + 1).min(SG_COLS);
        }
    }
}

impl Default for SpectrogramAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
