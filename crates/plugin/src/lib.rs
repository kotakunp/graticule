//! Graticule plugin suite: the full visualizer, one plugin per meter, and the Audio Server plugin
//! that streams audio to the standalone app. All of them are built into one VST3 / CLAP bundle.

use graticule_core::net::{ServerStream, ServerTarget, DEFAULT_SERVER_PORT};
use graticule_core::registry::{self, PeerShared};
use graticule_core::settings::{ModuleKind, VizSettings};
use graticule_core::tap::{AudioTap, SourceShared, TransportInfo};
use graticule_core::tools::presets;
use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use serde::{Deserialize, Serialize};
use std::marker::PhantomData;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};

mod editor;

/// Compile-time description of one plugin in the suite.
pub trait Variant: 'static + Send + Sync {
    const NAME: &'static str;
    const CLAP_ID: &'static str;
    const VST3_ID: [u8; 16];
    const DESCRIPTION: &'static str;
    /// `None` is the full suite with every layout; otherwise a single-meter plugin.
    const MODULE: Option<ModuleKind>;
    const SERVER: bool = false;
    const SIZE: (u32, u32);
}

macro_rules! variant {
    ($ty:ident, $name:expr, $clap:expr, $vst3:expr, $desc:expr, $module:expr, $size:expr $(, server = $server:expr)?) => {
        pub struct $ty;
        impl Variant for $ty {
            const NAME: &'static str = $name;
            const CLAP_ID: &'static str = $clap;
            const VST3_ID: [u8; 16] = *$vst3;
            const DESCRIPTION: &'static str = $desc;
            const MODULE: Option<ModuleKind> = $module;
            const SIZE: (u32, u32) = $size;
            $(const SERVER: bool = $server;)?
        }
    };
}

variant!(
    Full,
    "Graticule",
    "com.graticule.graticule",
    b"GraticuleFullPlg",
    "Spectrum, spectrogram, waveform, oscilloscope, stereo, loudness, VU/PPM and tuner in one window",
    None,
    (1120, 660)
);
variant!(
    SpectrumOnly,
    "Graticule Spectrum",
    "com.graticule.spectrum",
    b"GraticuleSpecPlg",
    "Spectrum analyzer with RTA bars, targets and band listening",
    Some(ModuleKind::Spectrum),
    (760, 400)
);
variant!(
    SpectrogramOnly,
    "Graticule Spectrogram",
    "com.graticule.spectrogram",
    b"GraticuleSpecGrm",
    "Scrolling spectrogram",
    Some(ModuleKind::Spectrogram),
    (760, 400)
);
variant!(
    WaveformOnly,
    "Graticule Waveform",
    "com.graticule.waveform",
    b"GraticuleWavefrm",
    "Multi-band scrolling or bar-synced waveform",
    Some(ModuleKind::Waveform),
    (820, 300)
);
variant!(
    ScopeOnly,
    "Graticule Oscilloscope",
    "com.graticule.oscilloscope",
    b"GraticuleOscillo",
    "Pitch-tracking and beat-synced oscilloscope",
    Some(ModuleKind::Oscilloscope),
    (640, 360)
);
variant!(
    StereoOnly,
    "Graticule Stereo",
    "com.graticule.stereo",
    b"GraticuleStereoM",
    "Goniometer, polar level and correlation meters",
    Some(ModuleKind::Stereometer),
    (400, 440)
);
variant!(
    LoudnessOnly,
    "Graticule Loudness",
    "com.graticule.loudness",
    b"GraticuleLoudMtr",
    "EBU R128 / BS.1770 loudness, true peak, RMS and K-system meters",
    Some(ModuleKind::Loudness),
    (320, 480)
);
variant!(
    VuOnly,
    "Graticule VU",
    "com.graticule.vu",
    b"GraticuleVuMeter",
    "Analog VU and PPM (BBC, EBU, DIN, Nordic) meters",
    Some(ModuleKind::Vu),
    (540, 300)
);
variant!(
    TunerOnly,
    "Graticule Tuner",
    "com.graticule.tuner",
    b"GraticuleTunePlg",
    "Chromatic tuner with strobe and pitch history",
    Some(ModuleKind::Tuner),
    (440, 340)
);
variant!(
    ServerPlugin,
    "Graticule Audio Server",
    "com.graticule.server",
    b"GraticuleAudSrvr",
    "Streams audio to the Graticule standalone app (on this computer or over the network)",
    Some(ModuleKind::Loudness),
    (340, 460),
    server = true
);

/// Settings of the Audio Server plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub name: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { enabled: true, host: "127.0.0.1".into(), port: DEFAULT_SERVER_PORT, name: String::new() }
    }
}

impl ServerConfig {
    pub fn target(&self, fallback_name: &str) -> ServerTarget {
        ServerTarget {
            host: self.host.trim().to_owned(),
            port: self.port,
            name: if self.name.trim().is_empty() { fallback_name.to_owned() } else { self.name.trim().to_owned() },
        }
    }
}

/// Handoff of a new network producer to the audio thread (and of the old one back).
#[derive(Default)]
pub struct NetSlot {
    pub pending: Option<Option<rtrb::Producer<[f32; 2]>>>,
    pub retired: Option<rtrb::Producer<[f32; 2]>>,
}

/// State shared between the audio thread, the editor and the host.
pub struct Shared {
    pub src: Arc<SourceShared>,
    pub peer: Arc<PeerShared>,
    pub net: Mutex<NetSlot>,
    pub server: Mutex<Option<ServerStream>>,
}

#[derive(Params)]
pub struct GraticuleParams {
    #[persist = "editor-state"]
    pub editor_state: Arc<EguiState>,
    #[persist = "viz-settings"]
    pub settings: Arc<RwLock<VizSettings>>,
    #[persist = "server"]
    pub server: Arc<RwLock<ServerConfig>>,
}

fn initial_settings(module: Option<ModuleKind>) -> VizSettings {
    match module {
        Some(m) => {
            let mut s = VizSettings::single(m);
            s.layout.popped_out.clear();
            // Small single-meter windows: the toolbar appears when hovering the top edge.
            s.general.show_toolbar = false;
            s
        }
        None => presets::default_settings(),
    }
}

pub(crate) use graticule_core::lock;

pub struct Graticule<V: Variant> {
    params: Arc<GraticuleParams>,
    shared: Arc<Shared>,
    tap: AudioTap,
    channels: usize,
    _variant: PhantomData<V>,
}

impl<V: Variant> Default for Graticule<V> {
    fn default() -> Self {
        let (mut tap, src) = AudioTap::new(48_000.0, 2);
        let peer = registry::register("");
        tap.set_peer(Some(peer.clone()));
        Self {
            params: Arc::new(GraticuleParams {
                editor_state: EguiState::from_size(V::SIZE.0, V::SIZE.1),
                settings: Arc::new(RwLock::new(initial_settings(V::MODULE))),
                server: Arc::new(RwLock::new(ServerConfig::default())),
            }),
            shared: Arc::new(Shared { src, peer, net: Mutex::new(NetSlot::default()), server: Mutex::new(None) }),
            tap,
            channels: 2,
            _variant: PhantomData,
        }
    }
}

/// Peer display name: the instance name, or the plugin name with its id.
pub fn peer_name(s: &VizSettings, plugin: &str, id: u64) -> String {
    let n = s.general.instance_name.trim();
    if n.is_empty() {
        format!("{plugin} {id}")
    } else {
        n.to_owned()
    }
}

const fn layout(input: u32, aux: &'static [NonZeroU32], name: &'static str) -> AudioIOLayout {
    AudioIOLayout {
        main_input_channels: NonZeroU32::new(input),
        main_output_channels: NonZeroU32::new(input),
        aux_input_ports: aux,
        aux_output_ports: &[],
        names: PortNames {
            layout: Some(name),
            main_input: Some("Input"),
            main_output: Some("Output"),
            aux_inputs: &["Sidechain"],
            aux_outputs: &[],
        },
    }
}

const STEREO_AUX: &[NonZeroU32] = &[new_nonzero_u32(2)];
const MONO_AUX: &[NonZeroU32] = &[new_nonzero_u32(1)];

impl<V: Variant> Plugin for Graticule<V> {
    const NAME: &'static str = V::NAME;
    const VENDOR: &'static str = "Graticule";
    const URL: &'static str = "https://github.com/kotakunp/graticule";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        layout(2, STEREO_AUX, "Stereo + sidechain"),
        layout(2, &[], "Stereo"),
        layout(1, MONO_AUX, "Mono + sidechain"),
        layout(1, &[], "Mono"),
        layout(6, STEREO_AUX, "5.1 + sidechain"),
        layout(6, &[], "5.1"),
        layout(8, &[], "7.1"),
    ];

    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create::<V>(self.params.clone(), self.shared.clone())
    }

    fn initialize(&mut self, io: &AudioIOLayout, buffer_config: &BufferConfig, _context: &mut impl InitContext<Self>) -> bool {
        self.channels = io.main_input_channels.map(|c| c.get() as usize).unwrap_or(2);
        self.tap.configure(buffer_config.sample_rate, self.channels);
        if let Ok(s) = self.params.settings.read() {
            self.shared.peer.set_name(&peer_name(&s, V::NAME, self.shared.peer.id));
            self.shared.peer.set_color(s.general.instance_color);
        }
        if V::SERVER {
            let cfg = self.params.server.read().map(|c| c.clone()).unwrap_or_default();
            let mut server = lock(&self.shared.server);
            if cfg.enabled && server.is_none() {
                let (stream, producer) = ServerStream::start(self.shared.src.clone(), cfg.target(&self.shared.peer.name()));
                self.tap.set_net(Some(producer));
                *server = Some(stream);
            }
        }
        true
    }

    fn reset(&mut self) {
        self.tap.reset_loudness();
    }

    fn process(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, context: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let t = context.transport();
        self.tap.set_transport(TransportInfo {
            available: t.tempo.is_some(),
            playing: t.playing,
            tempo: t.tempo.unwrap_or(120.0),
            beat_pos: t.pos_beats(),
            time_sig: (t.time_sig_numerator.unwrap_or(4).max(1) as u32, t.time_sig_denominator.unwrap_or(4).max(1) as u32),
        });
        if V::SERVER {
            if let Ok(mut slot) = self.shared.net.try_lock() {
                if let Some(new) = slot.pending.take() {
                    let old = self.tap.replace_net(new);
                    if slot.retired.is_none() {
                        slot.retired = old;
                    } else {
                        // Put it back rather than freeing it here; the editor collects it later.
                        let again = self.tap.replace_net(old);
                        slot.pending = Some(again);
                    }
                }
            }
        }
        self.shared.src.gui_open.store(self.params.editor_state.is_open(), Ordering::Relaxed);

        {
            let n = buffer.samples();
            let main = buffer.as_slice_immutable();
            if main.is_empty() {
                return ProcessStatus::Normal;
            }
            let aux_slice: &[&mut [f32]] = aux.inputs.first().map(|b| b.as_slice_immutable()).unwrap_or(&[]);
            // Unconnected sidechain buses usually deliver silence; treat that as no sidechain.
            let aux_live = aux_slice.iter().any(|ch| ch.iter().any(|&x| x != 0.0));
            let aux_channels = if aux_live { aux_slice.len().min(2) } else { 0 };
            self.tap.process(n, main.len().min(self.channels.max(1)), |c, i| main[c][i], aux_channels, |c, i| aux_slice[c][i]);
        }
        self.tap.apply_monitor(buffer.as_slice());
        ProcessStatus::Normal
    }
}

impl<V: Variant> ClapPlugin for Graticule<V> {
    const CLAP_ID: &'static str = V::CLAP_ID;
    const CLAP_DESCRIPTION: Option<&'static str> = Some(V::DESCRIPTION);
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Analyzer,
        ClapFeature::Utility,
        ClapFeature::Stereo,
        ClapFeature::Mono,
        ClapFeature::Surround,
    ];
}

impl<V: Variant> Vst3Plugin for Graticule<V> {
    const VST3_CLASS_ID: [u8; 16] = V::VST3_ID;
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Analyzer, Vst3SubCategory::Tools];
}

nih_export_clap!(
    Graticule<Full>,
    Graticule<SpectrumOnly>,
    Graticule<SpectrogramOnly>,
    Graticule<WaveformOnly>,
    Graticule<ScopeOnly>,
    Graticule<StereoOnly>,
    Graticule<LoudnessOnly>,
    Graticule<VuOnly>,
    Graticule<TunerOnly>,
    Graticule<ServerPlugin>
);
nih_export_vst3!(
    Graticule<Full>,
    Graticule<SpectrumOnly>,
    Graticule<SpectrogramOnly>,
    Graticule<WaveformOnly>,
    Graticule<ScopeOnly>,
    Graticule<StereoOnly>,
    Graticule<LoudnessOnly>,
    Graticule<VuOnly>,
    Graticule<TunerOnly>,
    Graticule<ServerPlugin>
);

#[cfg(test)]
mod tests {
    use super::*;
    use graticule_core::settings::LayoutKind;

    #[test]
    fn full_suite_uses_the_default_layout_settings() {
        let s = initial_settings(None);
        assert_eq!(s, presets::default_settings());
        assert!(s.general.show_toolbar);
    }

    #[test]
    fn single_meter_plugin_clears_popouts_and_hides_toolbar() {
        let mut expected = VizSettings::single(ModuleKind::Tuner);
        expected.layout.popped_out.clear();
        expected.general.show_toolbar = false;
        let s = initial_settings(Some(ModuleKind::Tuner));
        assert_eq!(s, expected);
        assert_eq!(s.layout.kind, LayoutKind::Single);
        assert_eq!(s.layout.single, ModuleKind::Tuner);
        assert!(s.layout.popped_out.is_empty());
        assert!(!s.general.show_toolbar);
    }

    #[test]
    fn server_target_trims_and_falls_back_to_peer_name() {
        let cfg = ServerConfig { enabled: true, host: "  10.0.0.5 ".into(), port: 50000, name: "   ".into() };
        let t = cfg.target("Max Drums");
        assert_eq!(t.host, "10.0.0.5");
        assert_eq!(t.port, 50000);
        assert_eq!(t.name, "Max Drums");

        let cfg = ServerConfig { name: "  Bass Bus ".into(), ..ServerConfig::default() };
        let t = cfg.target("ignored");
        assert_eq!(t.host, "127.0.0.1");
        assert_eq!(t.port, DEFAULT_SERVER_PORT);
        assert_eq!(t.name, "Bass Bus");
    }

    #[test]
    fn peer_name_prefers_instance_name() {
        let mut s = VizSettings::default();
        assert_eq!(peer_name(&s, "Graticule Loudness", 7), "Graticule Loudness 7");
        s.general.instance_name = "  Master ".into();
        assert_eq!(peer_name(&s, "Graticule Loudness", 7), "Master");
    }
}
