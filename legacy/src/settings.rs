use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TopView {
    Waveform,
    Oscilloscope,
    LoudnessHistory,
}

impl TopView {
    pub const ALL: [TopView; 3] = [
        TopView::Waveform,
        TopView::Oscilloscope,
        TopView::LoudnessHistory,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TopView::Waveform => "Waveform",
            TopView::Oscilloscope => "Oscilloscope",
            TopView::LoudnessHistory => "Loudness",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MainView {
    Spectrum,
    Spectrogram,
}

impl MainView {
    pub const ALL: [MainView; 2] = [MainView::Spectrum, MainView::Spectrogram];

    pub fn label(self) -> &'static str {
        match self {
            MainView::Spectrum => "Spectrum",
            MainView::Spectrogram => "Spectrogram",
        }
    }
}

/// A mono signal derived from a stereo frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Mid,
    Side,
    Left,
    Right,
}

impl Signal {
    #[inline]
    pub fn sample(self, frame: [f32; 2]) -> f32 {
        match self {
            Signal::Mid => 0.5 * (frame[0] + frame[1]),
            Signal::Side => 0.5 * (frame[0] - frame[1]),
            Signal::Left => frame[0],
            Signal::Right => frame[1],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Signal::Mid => "Mid",
            Signal::Side => "Side",
            Signal::Left => "Left",
            Signal::Right => "Right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelMode {
    Mid,
    Side,
    Left,
    Right,
    LeftRight,
    MidSide,
}

impl ChannelMode {
    pub const ALL: [ChannelMode; 6] = [
        ChannelMode::Mid,
        ChannelMode::Side,
        ChannelMode::Left,
        ChannelMode::Right,
        ChannelMode::LeftRight,
        ChannelMode::MidSide,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ChannelMode::Mid => "Mid",
            ChannelMode::Side => "Side",
            ChannelMode::Left => "Left",
            ChannelMode::Right => "Right",
            ChannelMode::LeftRight => "Left + Right",
            ChannelMode::MidSide => "Mid + Side",
        }
    }

    pub fn signals(self) -> &'static [Signal] {
        match self {
            ChannelMode::Mid => &[Signal::Mid],
            ChannelMode::Side => &[Signal::Side],
            ChannelMode::Left => &[Signal::Left],
            ChannelMode::Right => &[Signal::Right],
            ChannelMode::LeftRight => &[Signal::Left, Signal::Right],
            ChannelMode::MidSide => &[Signal::Mid, Signal::Side],
        }
    }
}

/// GUI-only visualization settings, persisted with the plugin state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VizSettings {
    pub top_view: TopView,
    pub main_view: MainView,
    pub show_stereo: bool,
    pub show_levels: bool,

    pub fft_size: usize,
    pub spectrum_channels: ChannelMode,
    pub slope_db_per_oct: f32,
    pub spectrum_decay_db_per_s: f32,
    pub spectrum_peak_hold: bool,
    pub spectrum_min_db: f32,
    pub spectrum_max_db: f32,

    pub spectrogram_speed: f32,
    pub spectrogram_min_db: f32,
    pub spectrogram_max_db: f32,

    pub waveform_seconds: f32,
    pub waveform_band_colors: bool,

    pub scope_ms: f32,
    pub scope_trigger: bool,

    pub gonio_auto_gain: bool,

    pub rms_window_ms: f32,
    pub peak_hold_s: f32,
    pub lufs_target: f32,
    pub loudness_history_s: f32,
}

impl Default for VizSettings {
    fn default() -> Self {
        Self {
            top_view: TopView::Waveform,
            main_view: MainView::Spectrum,
            show_stereo: true,
            show_levels: true,

            fft_size: 8192,
            spectrum_channels: ChannelMode::Mid,
            slope_db_per_oct: 4.5,
            spectrum_decay_db_per_s: 60.0,
            spectrum_peak_hold: true,
            spectrum_min_db: -90.0,
            spectrum_max_db: 0.0,

            spectrogram_speed: 90.0,
            spectrogram_min_db: -100.0,
            spectrogram_max_db: -10.0,

            waveform_seconds: 4.0,
            waveform_band_colors: true,

            scope_ms: 25.0,
            scope_trigger: true,

            gonio_auto_gain: true,

            rms_window_ms: 300.0,
            peak_hold_s: 2.0,
            lufs_target: -14.0,
            loudness_history_s: 60.0,
        }
    }
}
