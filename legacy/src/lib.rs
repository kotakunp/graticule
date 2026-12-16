use atomic_float::AtomicF32;
use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};

mod analysis;
#[cfg(feature = "demo")]
mod demo;
mod editor;
mod loudness;
mod settings;

use loudness::{LoudnessMeter, LoudnessShared};
use settings::VizSettings;

/// Frames buffered between the audio thread and the GUI. The GUI drains this every frame, so this
/// only needs to cover a few hundred milliseconds even at high sample rates.
const RING_CAPACITY: usize = 1 << 16;

/// State shared between the audio thread and the editor.
pub struct SharedState {
    pub sample_rate: AtomicF32,
    pub consumer: Mutex<rtrb::Consumer<[f32; 2]>>,
    pub loudness: LoudnessShared,
}

pub struct Meterbox {
    params: Arc<MeterboxParams>,
    shared: Arc<SharedState>,
    producer: rtrb::Producer<[f32; 2]>,
    loudness: LoudnessMeter,
    #[cfg(feature = "demo")]
    demo: demo::DemoSignal,
}

#[derive(Params)]
pub struct MeterboxParams {
    #[persist = "editor-state"]
    editor_state: Arc<EguiState>,

    #[persist = "viz-settings"]
    settings: Arc<RwLock<VizSettings>>,
}

impl Default for MeterboxParams {
    fn default() -> Self {
        Self {
            editor_state: EguiState::from_size(1120, 640),
            settings: Arc::new(RwLock::new(VizSettings::default())),
        }
    }
}

impl Default for Meterbox {
    fn default() -> Self {
        let (producer, consumer) = rtrb::RingBuffer::new(RING_CAPACITY);
        Self {
            params: Arc::new(MeterboxParams::default()),
            shared: Arc::new(SharedState {
                sample_rate: AtomicF32::new(48_000.0),
                consumer: Mutex::new(consumer),
                loudness: LoudnessShared::new(),
            }),
            producer,
            loudness: LoudnessMeter::new(48_000.0),
            #[cfg(feature = "demo")]
            demo: demo::DemoSignal::new(),
        }
    }
}

impl Plugin for Meterbox {
    const NAME: &'static str = "Meterbox";
    const VENDOR: &'static str = "Meterbox";
    const URL: &'static str = "https://example.com/meterbox";
    const EMAIL: &'static str = "info@example.com";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(1),
            ..AudioIOLayout::const_default()
        },
    ];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        editor::create(self.params.clone(), self.shared.clone())
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        self.shared
            .sample_rate
            .store(buffer_config.sample_rate, Ordering::Relaxed);
        self.loudness.set_sample_rate(buffer_config.sample_rate);
        true
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        if self.shared.loudness.reset.swap(false, Ordering::AcqRel) {
            self.loudness.reset();
        }

        #[cfg(feature = "demo")]
        {
            let sample_rate = self.shared.sample_rate.load(Ordering::Relaxed);
            for mut frame in buffer.iter_samples() {
                let [l, r] = self.demo.next(sample_rate);
                let n = frame.len();
                for (ch, sample) in frame.iter_mut().enumerate() {
                    *sample = if n == 1 { 0.5 * (l + r) } else if ch == 0 { l } else { r };
                }
            }
        }

        let gui_open = self.params.editor_state.is_open();
        let num_samples = buffer.samples();
        let channels = buffer.as_slice_immutable();
        if channels.is_empty() {
            return ProcessStatus::Normal;
        }
        let mono = channels.len() < 2;
        let loudness_channels = if mono { 1 } else { 2 };

        for i in 0..num_samples {
            let l = channels[0][i];
            let r = if mono { l } else { channels[1][i] };
            self.loudness
                .process(l, r, loudness_channels, &self.shared.loudness);
            if gui_open {
                // A full ring means the GUI stalled; dropping frames is fine for visualization.
                let _ = self.producer.push([l, r]);
            }
        }

        ProcessStatus::Normal
    }
}

impl ClapPlugin for Meterbox {
    const CLAP_ID: &'static str = "com.meterbox.meterbox";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Spectrum, spectrogram, waveform, oscilloscope, stereo and loudness meters");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Analyzer,
        ClapFeature::Utility,
        ClapFeature::Stereo,
        ClapFeature::Mono,
    ];
}

impl Vst3Plugin for Meterbox {
    const VST3_CLASS_ID: [u8; 16] = *b"MeterboxVizPlugn";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Analyzer];
}

nih_export_clap!(Meterbox);
nih_export_vst3!(Meterbox);
