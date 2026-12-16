//! Persisted visualization settings. Everything here is saved with the plugin state, in presets,
//! and in the standalone app's config.

use crate::dsp::WindowKind;
use crate::theme::{ColorMap, Theme};
use egui::Color32;
use serde::{Deserialize, Serialize};

macro_rules! labeled_enum {
    ($name:ident { $($variant:ident => $label:expr),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            pub fn label(self) -> &'static str {
                match self { $($name::$variant => $label),+ }
            }
        }
    };
}

labeled_enum!(ModuleKind {
    Spectrum => "Spectrum",
    Spectrogram => "Spectrogram",
    Waveform => "Waveform",
    Oscilloscope => "Oscilloscope",
    Stereometer => "Stereometer",
    Loudness => "Loudness",
    Vu => "VU / PPM",
    Tuner => "Tuner",
    History => "Loudness History",
    Report => "Loudness Report",
});

labeled_enum!(Signal {
    Mid => "Mid",
    Side => "Side",
    Left => "Left",
    Right => "Right",
});

impl Signal {
    #[inline]
    pub fn sample(self, f: [f32; 2]) -> f32 {
        match self {
            Signal::Mid => 0.5 * (f[0] + f[1]),
            Signal::Side => 0.5 * (f[0] - f[1]),
            Signal::Left => f[0],
            Signal::Right => f[1],
        }
    }
}

labeled_enum!(ChannelMode {
    Mid => "Mid",
    Side => "Side",
    Left => "Left",
    Right => "Right",
    LeftRight => "Left + Right",
    MidSide => "Mid + Side",
});

impl ChannelMode {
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

labeled_enum!(FreqScale { Log => "Logarithmic", Linear => "Linear", Mel => "Mel" });
labeled_enum!(SpectrumStyle {
    Line => "Line",
    Filled => "Filled",
    ColorMapped => "Color map",
    Bars => "Bars (RTA)",
    Mirrored => "Mirrored",
    Radial => "Radial",
});
labeled_enum!(BarBands {
    Octave => "1/1 octave (ISO)",
    Third => "1/3 octave (ISO)",
    Sixth => "1/6 octave",
    Twelfth => "1/12 octave",
    Semitone => "Semitones",
});
labeled_enum!(SpecChannel {
    Mid => "Mid",
    Side => "Side",
    MidSide => "Mid + Side",
    Left => "Left",
    Right => "Right",
});
labeled_enum!(Orientation { Horizontal => "Horizontal", Vertical => "Vertical" });
labeled_enum!(WaveColor {
    MultiBand => "Multi-band (RGB)",
    Stacked => "Stacked bands (DJ)",
    Solid => "Solid",
    ColorMap => "Color map",
});
labeled_enum!(Timecode { Off => "Off", Time => "Time", Bars => "Bars & beats" });
labeled_enum!(AmpScale { Linear => "Linear", Db => "Decibel" });
labeled_enum!(ScopeChannels {
    Mid => "Mid",
    Side => "Side",
    Left => "Left",
    Right => "Right",
    LeftRight => "Left + Right",
});

impl ScopeChannels {
    pub fn signals(self) -> &'static [Signal] {
        match self {
            ScopeChannels::Mid => &[Signal::Mid],
            ScopeChannels::Side => &[Signal::Side],
            ScopeChannels::Left => &[Signal::Left],
            ScopeChannels::Right => &[Signal::Right],
            ScopeChannels::LeftRight => &[Signal::Left, Signal::Right],
        }
    }

    /// Signal used for triggering and pitch detection.
    pub fn primary(self) -> Signal {
        match self {
            ScopeChannels::LeftRight => Signal::Mid,
            other => other.signals()[0],
        }
    }
}
labeled_enum!(Trigger {
    Free => "Free running",
    ZeroCrossing => "Zero crossing",
    Pitch => "Pitch tracking",
    Beat => "Beat sync",
});
labeled_enum!(StereoMode {
    Lissajous => "Lissajous",
    Scaled => "Scaled",
    Polar => "Polar (linear)",
    PolarLevel => "Polar level",
});
labeled_enum!(StereoColor { Solid => "Solid", Rgb => "RGB", MultiBand => "Multi-band" });
labeled_enum!(RmsMode {
    Fast => "RMS Fast (300 ms)",
    Slow => "RMS Slow (1 s)",
    Custom => "Custom",
});
labeled_enum!(MeterScale {
    Dbfs => "dBFS",
    K20 => "K-20",
    K14 => "K-14",
    K12 => "K-12",
});
labeled_enum!(VuKind {
    Vu => "VU",
    PpmBbc => "PPM BBC (IIa)",
    PpmEbu => "PPM EBU (IIb)",
    PpmDin => "PPM DIN (I)",
    PpmNordic => "PPM Nordic (I)",
});
labeled_enum!(VuChannel {
    Left => "Left",
    Right => "Right",
    Mid => "Mid",
    Side => "Side",
    LrMax => "LR max",
    Stereo => "Stereo (2 needles)",
});
labeled_enum!(LayoutKind {
    Studio => "Studio",
    Quad => "Quad",
    Horizontal => "Horizontal bar",
    Vertical => "Vertical stack",
    Grid => "Grid",
    Single => "Single meter",
});
labeled_enum!(ListenMode {
    Stereo => "Stereo",
    Mono => "Mono",
    Side => "Side",
    Left => "Left",
    Right => "Right",
    Swap => "Swap L/R",
});

impl MeterScale {
    /// Offset added to dBFS so that the K-system reference reads 0.
    pub fn offset(self) -> f32 {
        match self {
            MeterScale::Dbfs => 0.0,
            MeterScale::K20 => 20.0,
            MeterScale::K14 => 14.0,
            MeterScale::K12 => 12.0,
        }
    }
}

/// A spectrum curve stored on the analysis grid (see `dsp::grid`), without slope applied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub name: String,
    pub db: Vec<f32>,
    pub visible: bool,
    pub color: Color32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpectrumSettings {
    pub channels: ChannelMode,
    pub fft_size: usize,
    pub multi_resolution: bool,
    pub window: WindowKind,
    pub slope: f32,
    pub attack_ms: f32,
    pub release_db_s: f32,
    /// Fractional-octave smoothing width in octaves (0 = off).
    pub smoothing: f32,
    pub style: SpectrumStyle,
    pub bar_bands: BarBands,
    pub freq_scale: FreqScale,
    pub min_freq: f32,
    pub max_freq: f32,
    pub min_db: f32,
    pub max_db: f32,
    pub peak_hold: bool,
    pub peak_release_db_s: f32,
    pub average: bool,
    pub average_s: f32,
    pub threshold_enabled: bool,
    pub threshold_db: f32,
    pub peak_readout: bool,
    pub piano: bool,
    pub width_overlay: bool,
    pub sidechain_overlay: bool,
    pub instance_overlay: bool,
    pub masking: bool,
    pub masking_range_db: f32,
    pub color_map: ColorMap,
    pub fill_alpha: f32,
    pub target: Option<Curve>,
    pub show_target: bool,
    pub target_align: bool,
    pub target_offset_db: f32,
    pub target_difference: bool,
    pub snapshots: Vec<Curve>,
    pub ref_lines: Vec<f32>,
}

impl Default for SpectrumSettings {
    fn default() -> Self {
        Self {
            channels: ChannelMode::Mid,
            fft_size: 8192,
            multi_resolution: true,
            window: WindowKind::Hann,
            slope: 4.5,
            attack_ms: 0.0,
            release_db_s: 60.0,
            smoothing: 0.0,
            style: SpectrumStyle::Filled,
            bar_bands: BarBands::Third,
            freq_scale: FreqScale::Log,
            min_freq: 20.0,
            max_freq: 20_000.0,
            min_db: -90.0,
            max_db: 0.0,
            peak_hold: true,
            peak_release_db_s: 3.0,
            average: false,
            average_s: 5.0,
            threshold_enabled: false,
            threshold_db: -30.0,
            peak_readout: true,
            piano: false,
            width_overlay: false,
            sidechain_overlay: true,
            instance_overlay: true,
            masking: false,
            masking_range_db: 6.0,
            color_map: ColorMap::builtin("Classic"),
            fill_alpha: 0.32,
            target: None,
            show_target: true,
            target_align: true,
            target_offset_db: 0.0,
            target_difference: false,
            snapshots: Vec::new(),
            ref_lines: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpectrogramSettings {
    pub channel: SpecChannel,
    pub orientation: Orientation,
    pub fft_size: usize,
    pub multi_resolution: bool,
    pub freq_scale: FreqScale,
    pub min_freq: f32,
    pub max_freq: f32,
    pub min_db: f32,
    pub max_db: f32,
    pub slope: f32,
    pub time_span_s: f32,
    pub color_map: ColorMap,
    pub show_grid: bool,
}

impl Default for SpectrogramSettings {
    fn default() -> Self {
        Self {
            channel: SpecChannel::Mid,
            orientation: Orientation::Horizontal,
            fft_size: 4096,
            multi_resolution: true,
            freq_scale: FreqScale::Log,
            min_freq: 20.0,
            max_freq: 20_000.0,
            min_db: -100.0,
            max_db: -10.0,
            slope: 4.5,
            time_span_s: 8.0,
            color_map: ColorMap::builtin("Inferno"),
            show_grid: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveformSettings {
    pub primary: Signal,
    pub secondary: Option<Signal>,
    pub color: WaveColor,
    pub time_span_s: f32,
    pub loop_mode: bool,
    /// Loop length in beats (loop mode with a host transport).
    pub loop_beats: f32,
    pub band_history: bool,
    pub show_rms: bool,
    pub timecode: Timecode,
    pub amplitude: AmpScale,
    pub gain_db: f32,
    pub color_map: ColorMap,
}

impl Default for WaveformSettings {
    fn default() -> Self {
        Self {
            primary: Signal::Mid,
            secondary: None,
            color: WaveColor::MultiBand,
            time_span_s: 4.0,
            loop_mode: false,
            loop_beats: 4.0,
            band_history: false,
            show_rms: true,
            timecode: Timecode::Bars,
            amplitude: AmpScale::Linear,
            gain_db: 0.0,
            color_map: ColorMap::builtin("Turbo"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScopeSettings {
    pub channels: ScopeChannels,
    pub trigger: Trigger,
    pub window_ms: f32,
    pub cycles: u32,
    pub beats: f32,
    pub auto_gain: bool,
    pub gain_db: f32,
    pub persistence: u32,
    pub fill: bool,
    pub show_pitch: bool,
    pub ms_grid: bool,
    pub sidechain_layer: bool,
    pub instance_layers: bool,
    pub layer_offset_ms: f32,
}

impl Default for ScopeSettings {
    fn default() -> Self {
        Self {
            channels: ScopeChannels::Mid,
            trigger: Trigger::Pitch,
            window_ms: 25.0,
            cycles: 3,
            beats: 1.0,
            auto_gain: false,
            gain_db: 0.0,
            persistence: 4,
            fill: false,
            show_pitch: true,
            ms_grid: true,
            sidechain_layer: true,
            instance_layers: true,
            layer_offset_ms: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StereoSettings {
    pub mode: StereoMode,
    pub color: StereoColor,
    pub window_ms: f32,
    pub point_size: f32,
    pub auto_gain: bool,
    pub show_correlation: bool,
    pub show_balance: bool,
    pub band_correlation: bool,
    pub correlation_history: bool,
}

impl Default for StereoSettings {
    fn default() -> Self {
        Self {
            mode: StereoMode::Lissajous,
            color: StereoColor::Solid,
            window_ms: 40.0,
            point_size: 1.6,
            auto_gain: true,
            show_correlation: true,
            show_balance: true,
            band_correlation: false,
            correlation_history: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoudnessSettings {
    pub show_readout: bool,
    pub show_peak_bars: bool,
    pub show_lufs_bars: bool,
    pub horizontal: bool,
    pub rms_mode: RmsMode,
    pub rms_custom_ms: f32,
    pub rms_plus3: bool,
    pub scale: MeterScale,
    pub meter_min_db: f32,
    pub target_lufs: f32,
    pub peak_hold_s: f32,
    pub show_crest: bool,
    pub show_psr_plr: bool,
    pub reset_on_play: bool,
    pub pause_when_stopped: bool,
}

impl Default for LoudnessSettings {
    fn default() -> Self {
        Self {
            show_readout: true,
            show_peak_bars: true,
            show_lufs_bars: true,
            horizontal: false,
            rms_mode: RmsMode::Fast,
            rms_custom_ms: 600.0,
            rms_plus3: false,
            scale: MeterScale::Dbfs,
            meter_min_db: -60.0,
            target_lufs: -14.0,
            peak_hold_s: 2.0,
            show_crest: true,
            show_psr_plr: true,
            reset_on_play: false,
            pause_when_stopped: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VuSettings {
    pub kind: VuKind,
    pub channel: VuChannel,
    pub calibration_dbfs: f32,
    pub peak_dbfs: f32,
    pub clip_dbfs: f32,
}

impl Default for VuSettings {
    fn default() -> Self {
        Self {
            kind: VuKind::Vu,
            channel: VuChannel::Stereo,
            calibration_dbfs: -18.0,
            peak_dbfs: -6.0,
            clip_dbfs: -0.5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TunerSettings {
    pub signal: Signal,
    pub a4_hz: f32,
    pub show_history: bool,
}

impl Default for TunerSettings {
    fn default() -> Self {
        Self {
            signal: Signal::Mid,
            a4_hz: 440.0,
            show_history: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    pub span_s: f32,
    pub min_db: f32,
    pub max_db: f32,
    pub show_momentary: bool,
    pub show_short_term: bool,
    pub show_integrated: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            span_s: 60.0,
            min_db: -54.0,
            max_db: 0.0,
            show_momentary: true,
            show_short_term: true,
            show_integrated: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Platform {
    pub name: String,
    pub target_lufs: f32,
    pub true_peak_limit: f32,
    /// Whether the platform also turns quiet tracks up (otherwise it only turns down).
    pub boosts: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportSettings {
    pub platforms: Vec<Platform>,
    pub preview_platform: usize,
}

impl Default for ReportSettings {
    fn default() -> Self {
        let p = |name: &str, target: f32, tp: f32, boosts: bool| Platform {
            name: name.to_owned(),
            target_lufs: target,
            true_peak_limit: tp,
            boosts,
        };
        Self {
            platforms: vec![
                p("Spotify", -14.0, -1.0, true),
                p("Spotify Loud", -11.0, -1.0, true),
                p("Apple Music", -16.0, -1.0, true),
                p("YouTube", -14.0, -1.0, false),
                p("Amazon Music", -14.0, -2.0, true),
                p("Tidal", -14.0, -1.0, false),
                p("Deezer", -15.0, -1.0, false),
                p("SoundCloud", -14.0, -1.0, false),
                p("EBU R128 (broadcast)", -23.0, -1.0, true),
                p("ATSC A/85 (US TV)", -24.0, -2.0, true),
                p("Netflix", -27.0, -2.0, true),
                p("Podcast", -16.0, -1.0, true),
            ],
            preview_platform: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub module: ModuleKind,
    pub weight: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSettings {
    pub kind: LayoutKind,
    pub studio_top: ModuleKind,
    pub studio_main: ModuleKind,
    pub studio_side: ModuleKind,
    pub studio_right: ModuleKind,
    pub studio_top_weight: f32,
    pub studio_right_width: f32,
    pub quad: [ModuleKind; 4],
    pub quad_loudness_overlay: bool,
    pub bar: Vec<Slot>,
    pub grid_cols: usize,
    pub grid_rows: usize,
    pub grid: Vec<Option<ModuleKind>>,
    pub single: ModuleKind,
    pub popped_out: Vec<ModuleKind>,
}

impl Default for LayoutSettings {
    fn default() -> Self {
        let slot = |module, weight| Slot { module, weight };
        Self {
            kind: LayoutKind::Studio,
            studio_top: ModuleKind::Waveform,
            studio_main: ModuleKind::Spectrum,
            studio_side: ModuleKind::Stereometer,
            studio_right: ModuleKind::Loudness,
            studio_top_weight: 0.38,
            studio_right_width: 210.0,
            quad: [
                ModuleKind::Spectrogram,
                ModuleKind::Waveform,
                ModuleKind::Spectrum,
                ModuleKind::Stereometer,
            ],
            quad_loudness_overlay: true,
            bar: vec![
                slot(ModuleKind::Waveform, 2.0),
                slot(ModuleKind::Spectrum, 2.0),
                slot(ModuleKind::Stereometer, 1.0),
                slot(ModuleKind::Loudness, 0.8),
            ],
            grid_cols: 3,
            grid_rows: 2,
            grid: vec![
                Some(ModuleKind::Spectrum),
                Some(ModuleKind::Spectrogram),
                Some(ModuleKind::Loudness),
                Some(ModuleKind::Oscilloscope),
                Some(ModuleKind::Stereometer),
                Some(ModuleKind::Vu),
            ],
            single: ModuleKind::Spectrum,
            popped_out: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub rate_hz: f32,
}

impl Default for OscSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_owned(),
            port: 9000,
            rate_hz: 30.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub zoom: f32,
    /// Frame rate cap, 0 = the display's refresh rate. (Renamed from `analysis_fps`, whose old
    /// 60 fps default made high-refresh displays stutter.)
    pub fps_limit: f32,
    /// Pace incoming audio evenly across frames so scrolling and traces move smoothly.
    pub smooth_motion: bool,
    pub show_perf: bool,
    pub show_toolbar: bool,
    pub hover_readouts: bool,
    pub link_time_spans: bool,
    pub instance_name: String,
    pub instance_color: Color32,
    pub osc: OscSettings,
    pub input_trim_db: f32,
    pub clip_buffer: bool,
    pub clip_seconds: f32,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            fps_limit: 0.0,
            smooth_motion: true,
            show_perf: false,
            show_toolbar: true,
            hover_readouts: true,
            link_time_spans: false,
            instance_name: String::new(),
            instance_color: Color32::from_rgb(255, 120, 200),
            osc: OscSettings::default(),
            input_trim_db: 0.0,
            clip_buffer: true,
            clip_seconds: 30.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VizSettings {
    pub layout: LayoutSettings,
    pub theme: Theme,
    pub general: GeneralSettings,
    pub spectrum: SpectrumSettings,
    pub spectrogram: SpectrogramSettings,
    pub waveform: WaveformSettings,
    pub scope: ScopeSettings,
    pub stereo: StereoSettings,
    pub loudness: LoudnessSettings,
    pub vu: VuSettings,
    pub tuner: TunerSettings,
    pub history: HistorySettings,
    pub report: ReportSettings,
}

impl Default for VizSettings {
    fn default() -> Self {
        let mut s = Self {
            layout: LayoutSettings::default(),
            theme: Theme::default(),
            general: GeneralSettings::default(),
            spectrum: SpectrumSettings::default(),
            spectrogram: SpectrogramSettings::default(),
            waveform: WaveformSettings::default(),
            scope: ScopeSettings::default(),
            stereo: StereoSettings::default(),
            loudness: LoudnessSettings::default(),
            vu: VuSettings::default(),
            tuner: TunerSettings::default(),
            history: HistorySettings::default(),
            report: ReportSettings::default(),
        };
        s.apply_theme(Theme::default());
        s
    }
}

impl VizSettings {
    /// Switches theme (keeping the brightness) and the spectrogram colors that go with it.
    pub fn apply_theme(&mut self, t: Theme) {
        let brightness = self.theme.brightness;
        if ColorMap::builtins().iter().any(|m| m.name == t.color_map) {
            self.spectrogram.color_map = ColorMap::builtin(&t.color_map);
        }
        self.theme = t;
        self.theme.brightness = brightness;
    }

    /// Switches theme colors but keeps the current look.
    pub fn apply_colors(&mut self, t: Theme) {
        let look = self.theme.look;
        self.apply_theme(t);
        self.theme.look = look;
    }

    /// Applies a style preset, with its own theme colors when `with_colors` is set.
    pub fn apply_style(&mut self, skin: crate::theme::Skin, with_colors: bool) {
        if with_colors {
            self.apply_theme(skin.theme());
        } else {
            self.theme.look = skin.look();
        }
    }

    /// Settings for a plugin that shows a single meter.
    pub fn single(module: ModuleKind) -> Self {
        let mut s = Self::default();
        s.layout.kind = LayoutKind::Single;
        s.layout.single = module;
        s
    }

    /// Modules currently placed in the main window's layout (excluding popped-out ones).
    pub fn layout_modules(&self) -> Vec<ModuleKind> {
        let l = &self.layout;
        let mut v: Vec<ModuleKind> = match l.kind {
            LayoutKind::Studio => vec![l.studio_top, l.studio_main, l.studio_side, l.studio_right],
            LayoutKind::Quad => {
                let mut q = l.quad.to_vec();
                if l.quad_loudness_overlay {
                    q.push(ModuleKind::Loudness);
                }
                q
            }
            LayoutKind::Horizontal | LayoutKind::Vertical => l.bar.iter().map(|s| s.module).collect(),
            LayoutKind::Grid => l.grid.iter().flatten().copied().collect(),
            LayoutKind::Single => vec![l.single],
        };
        v.retain(|m| !l.popped_out.contains(m));
        v.extend(l.popped_out.iter().copied());
        v.sort_by_key(|m| *m as u8);
        v.dedup();
        v
    }
}
