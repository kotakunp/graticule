use crate::dsp::BandSplit;
use crate::settings::WaveformSettings;

pub const WAVE_COLS: usize = 2048;

#[derive(Clone, Copy, Debug)]
pub struct WaveCol {
    pub min: f32,
    pub max: f32,
    pub min2: f32,
    pub max2: f32,
    pub rms: f32,
    pub bands: [f32; 3],
    /// Beat position at the column start, NaN without transport.
    pub beat: f32,
    pub frame: u64,
    pub valid: bool,
}

impl Default for WaveCol {
    fn default() -> Self {
        Self {
            min: 0.0,
            max: 0.0,
            min2: 0.0,
            max2: 0.0,
            rms: 0.0,
            bands: [0.0; 3],
            beat: f32::NAN,
            frame: 0,
            valid: false,
        }
    }
}

struct Acc {
    min: f32,
    max: f32,
    min2: f32,
    max2: f32,
    sq: f32,
    bands: [f32; 3],
    n: usize,
    beat: f32,
    frame: u64,
}

impl Acc {
    fn new() -> Self {
        Self {
            min: f32::MAX,
            max: f32::MIN,
            min2: f32::MAX,
            max2: f32::MIN,
            sq: 0.0,
            bands: [0.0; 3],
            n: 0,
            beat: f32::NAN,
            frame: 0,
        }
    }
}

/// Scrolling (or beat-looped) min/max waveform with per-column band energy.
pub struct WaveformAnalyzer {
    pub cols: Vec<WaveCol>,
    /// Next column to write (scroll mode) or the playhead (loop mode).
    pub write: usize,
    /// Columns completed since start (scroll mode), for drawing bins that stay put as they scroll.
    pub written: u64,
    pub samples_per_col: usize,
    pub looping: bool,
    pub loop_has_beat: bool,
    config: (u32, u32, bool, u32),
    split: BandSplit,
    acc: Acc,
    loop_col: Option<usize>,
}

impl WaveformAnalyzer {
    pub fn new() -> Self {
        Self {
            cols: vec![WaveCol::default(); WAVE_COLS],
            write: 0,
            written: 0,
            samples_per_col: 1,
            looping: false,
            loop_has_beat: false,
            config: (0, 0, false, 0),
            split: BandSplit::default(),
            acc: Acc::new(),
            loop_col: None,
        }
    }

    pub fn clear(&mut self) {
        self.cols.fill(WaveCol::default());
        self.acc = Acc::new();
        self.loop_col = None;
    }

    pub fn configure(&mut self, s: &WaveformSettings, sr: f32) {
        let key = (s.time_span_s.to_bits(), sr.to_bits(), s.loop_mode, s.loop_beats.to_bits());
        if self.config == key {
            return;
        }
        self.config = key;
        self.samples_per_col = ((s.time_span_s * sr) / WAVE_COLS as f32).max(1.0) as usize;
        self.split = BandSplit::new(sr);
        self.looping = s.loop_mode;
        self.clear();
    }

    fn flush(&mut self, col: usize) {
        let a = &self.acc;
        if a.n == 0 {
            return;
        }
        let n = a.n as f32;
        self.cols[col] = WaveCol {
            min: a.min,
            max: a.max,
            min2: if a.min2 == f32::MAX { 0.0 } else { a.min2 },
            max2: if a.max2 == f32::MIN { 0.0 } else { a.max2 },
            rms: (a.sq / n).sqrt(),
            bands: [(a.bands[0] / n).sqrt(), (a.bands[1] / n).sqrt(), (a.bands[2] / n).sqrt()],
            beat: a.beat,
            frame: a.frame,
            valid: true,
        };
        self.acc = Acc::new();
    }

    #[inline]
    pub fn push(&mut self, s: &WaveformSettings, f: [f32; 2], frame: u64, beat: Option<f64>) {
        let x = s.primary.sample(f);
        let b = self.split.process(x);
        let a = &mut self.acc;
        if a.n == 0 {
            a.beat = beat.map(|b| b as f32).unwrap_or(f32::NAN);
            a.frame = frame;
        }
        a.min = a.min.min(x);
        a.max = a.max.max(x);
        if let Some(sec) = s.secondary {
            let y = sec.sample(f);
            a.min2 = a.min2.min(y);
            a.max2 = a.max2.max(y);
        }
        a.sq += x * x;
        a.bands[0] += b[0] * b[0];
        a.bands[1] += b[1] * b[1];
        a.bands[2] += b[2] * b[2];
        a.n += 1;

        if s.loop_mode {
            let target = match beat {
                Some(bt) if bt >= 0.0 => {
                    self.loop_has_beat = true;
                    let span = s.loop_beats.max(0.25) as f64;
                    (((bt / span).fract() * WAVE_COLS as f64) as usize).min(WAVE_COLS - 1)
                }
                _ => {
                    self.loop_has_beat = false;
                    ((frame / self.samples_per_col as u64) % WAVE_COLS as u64) as usize
                }
            };
            match self.loop_col {
                Some(c) if c != target => {
                    self.flush(c);
                    self.loop_col = Some(target);
                    self.write = target;
                }
                None => self.loop_col = Some(target),
                _ => {}
            }
        } else if self.acc.n >= self.samples_per_col {
            self.flush(self.write);
            self.write = (self.write + 1) % WAVE_COLS;
            self.written += 1;
        }
    }

    /// How far the column being filled is, 0..1.
    pub fn progress(&self) -> f32 {
        (self.acc.n as f32 / self.samples_per_col.max(1) as f32).min(1.0)
    }

    /// Column for display position `i` (0 = oldest/left) in scroll mode.
    pub fn scroll_col(&self, i: usize) -> &WaveCol {
        &self.cols[(self.write + i) % WAVE_COLS]
    }
}

impl Default for WaveformAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
