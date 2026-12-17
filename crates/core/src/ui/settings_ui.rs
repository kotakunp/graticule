//! The settings window: one tab per module plus general, layout, theme, instances and host.

use super::editors;
use super::{EnvInfo, HostCapability, HostKind, HostUi, Viz};
use crate::dsp::WindowKind;
use crate::settings::*;
use crate::tap::SourceShared;
use crate::tools::{dragout, recorder};
use egui::{vec2, RichText, Ui};
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Layout,
    Theme,
    Spectrum,
    Spectrogram,
    Waveform,
    Oscilloscope,
    Stereo,
    Loudness,
    Vu,
    Tuner,
    History,
    Report,
    Instances,
    Host,
}

impl SettingsTab {
    const ALL: &'static [SettingsTab] = &[
        SettingsTab::General,
        SettingsTab::Layout,
        SettingsTab::Theme,
        SettingsTab::Spectrum,
        SettingsTab::Spectrogram,
        SettingsTab::Waveform,
        SettingsTab::Oscilloscope,
        SettingsTab::Stereo,
        SettingsTab::Loudness,
        SettingsTab::Vu,
        SettingsTab::Tuner,
        SettingsTab::History,
        SettingsTab::Report,
        SettingsTab::Instances,
    ];

    /// Finds a tab by (the start of) its name, ignoring case and punctuation.
    pub fn from_name(name: &str) -> Option<SettingsTab> {
        let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let n = norm(name);
        if n.is_empty() {
            return None;
        }
        Self::ALL.iter().chain([SettingsTab::Host].iter()).copied().find(|t| norm(t.label()).starts_with(&n))
    }

    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Layout => "Layout",
            SettingsTab::Theme => "Theme",
            SettingsTab::Spectrum => "Spectrum",
            SettingsTab::Spectrogram => "Spectrogram",
            SettingsTab::Waveform => "Waveform",
            SettingsTab::Oscilloscope => "Oscilloscope",
            SettingsTab::Stereo => "Stereometer",
            SettingsTab::Loudness => "Loudness",
            SettingsTab::Vu => "VU / PPM",
            SettingsTab::Tuner => "Tuner",
            SettingsTab::History => "History",
            SettingsTab::Report => "Report",
            SettingsTab::Instances => "Instances",
            SettingsTab::Host => "Host",
        }
    }
}

pub fn tab_for(m: ModuleKind) -> SettingsTab {
    super::modules::descriptor(m).tab
}

fn combo<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: &mut T, all: &[T], name: fn(T) -> &'static str) {
    ui.label(label);
    egui::ComboBox::from_id_salt(label).selected_text(name(*value)).width(170.0).show_ui(ui, |ui| {
        for &v in all {
            ui.selectable_value(value, v, name(v));
        }
    });
    ui.end_row();
}

fn slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str) {
    ui.label(label);
    ui.add(egui::Slider::new(v, range).suffix(suffix));
    ui.end_row();
}

fn log_slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str) {
    ui.label(label);
    ui.add(egui::Slider::new(v, range).logarithmic(true).suffix(suffix));
    ui.end_row();
}

fn check(ui: &mut Ui, label: &str, v: &mut bool) {
    ui.label("");
    ui.checkbox(v, label);
    ui.end_row();
}

fn grid(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id).num_columns(2).spacing(vec2(14.0, 6.0)).min_col_width(130.0).show(ui, add);
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).strong().size(13.0));
}

fn fft_combo(ui: &mut Ui, label: &str, v: &mut usize, sizes: &[usize]) {
    ui.label(label);
    egui::ComboBox::from_id_salt(label).selected_text(format!("{v}")).width(170.0).show_ui(ui, |ui| {
        for &n in sizes {
            ui.selectable_value(v, n, format!("{n}"));
        }
    });
    ui.end_row();
}

fn module_combo(ui: &mut Ui, label: &str, v: &mut ModuleKind) {
    combo(ui, label, v, ModuleKind::ALL, ModuleKind::label);
}

pub fn window(viz: &mut Viz, ctx: &egui::Context, s: &mut VizSettings, src: &SourceShared, env: &EnvInfo, host: &mut dyn HostUi) {
    let mut open = viz.st.show_settings;
    egui::Window::new("Settings")
        .id(egui::Id::new("mb-settings"))
        .open(&mut open)
        .default_size(vec2(640.0, 520.0))
        .min_width(420.0)
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(112.0);
                    let mut tabs: Vec<SettingsTab> = SettingsTab::ALL.to_vec();
                    if host.settings_tab_name().is_some() {
                        tabs.push(SettingsTab::Host);
                    }
                    for t in tabs {
                        let label = if t == SettingsTab::Host { host.settings_tab_name().unwrap_or("Host") } else { t.label() };
                        if ui.selectable_label(viz.st.settings_tab == t, label).clicked() {
                            viz.st.settings_tab = t;
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().id_salt("mb-settings-scroll").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_min_width(300.0);
                    // The scroll area inherits the row's left-to-right layout otherwise.
                    ui.vertical(|ui| tab_content(viz, ui, s, src, env, host));
                });
            });
        });
    viz.st.show_settings = open;
}

fn tab_content(viz: &mut Viz, ui: &mut Ui, s: &mut VizSettings, src: &SourceShared, env: &EnvInfo, host: &mut dyn HostUi) {
    match viz.st.settings_tab {
        SettingsTab::General => general(viz, ui, s, src, env),
        SettingsTab::Layout => layout(ui, s),
        SettingsTab::Theme => editors::theme_editor(ui, s, &mut viz.st),
        SettingsTab::Spectrum => spectrum(viz, ui, s),
        SettingsTab::Spectrogram => {
            let g = &mut s.spectrogram;
            grid(ui, "sg", |ui| {
                combo(ui, "Channel", &mut g.channel, SpecChannel::ALL, SpecChannel::label);
                combo(ui, "Orientation", &mut g.orientation, Orientation::ALL, Orientation::label);
                fft_combo(ui, "FFT size", &mut g.fft_size, &[1024, 2048, 4096, 8192, 16384]);
                check(ui, "Multi-resolution (sharper highs, finer lows)", &mut g.multi_resolution);
                combo(ui, "Frequency scale", &mut g.freq_scale, FreqScale::ALL, FreqScale::label);
                log_slider(ui, "Lowest frequency", &mut g.min_freq, 10.0..=1000.0, " Hz");
                log_slider(ui, "Highest frequency", &mut g.max_freq, 1000.0..=24000.0, " Hz");
                slider(ui, "Floor", &mut g.min_db, -160.0..=-20.0, " dB");
                slider(ui, "Ceiling", &mut g.max_db, -60.0..=20.0, " dB");
                slider(ui, "Slope", &mut g.slope, -3.0..=9.0, " dB/oct");
                log_slider(ui, "Time span", &mut g.time_span_s, 0.5..=120.0, " s");
                check(ui, "Grid and labels", &mut g.show_grid);
            });
            heading(ui, "Color map");
            editors::color_map_editor(ui, "sg-map", &mut g.color_map, &mut viz.st);
        }
        SettingsTab::Waveform => {
            let w = &mut s.waveform;
            grid(ui, "wf", |ui| {
                combo(ui, "Signal", &mut w.primary, Signal::ALL, Signal::label);
                ui.label("Overlay signal");
                egui::ComboBox::from_id_salt("wf-sec")
                    .selected_text(w.secondary.map(|x| x.label()).unwrap_or("None"))
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut w.secondary, None, "None");
                        for &sig in Signal::ALL {
                            ui.selectable_value(&mut w.secondary, Some(sig), sig.label());
                        }
                    });
                ui.end_row();
                combo(ui, "Coloring", &mut w.color, WaveColor::ALL, WaveColor::label);
                log_slider(ui, "Time span", &mut w.time_span_s, 0.25..=120.0, " s");
                check(ui, "Loop mode (sync to host bars)", &mut w.loop_mode);
                slider(ui, "Loop length", &mut w.loop_beats, 1.0..=64.0, " beats");
                combo(ui, "Timecode", &mut w.timecode, Timecode::ALL, Timecode::label);
                combo(ui, "Amplitude", &mut w.amplitude, AmpScale::ALL, AmpScale::label);
                slider(ui, "Gain", &mut w.gain_db, -12.0..=36.0, " dB");
                check(ui, "RMS envelope", &mut w.show_rms);
                check(ui, "Band lanes", &mut w.band_history);
            });
            if w.color == WaveColor::ColorMap {
                heading(ui, "Color map");
                editors::color_map_editor(ui, "wf-map", &mut w.color_map, &mut viz.st);
            }
        }
        SettingsTab::Oscilloscope => {
            let o = &mut s.scope;
            grid(ui, "sc", |ui| {
                combo(ui, "Channels", &mut o.channels, ScopeChannels::ALL, ScopeChannels::label);
                combo(ui, "Trigger", &mut o.trigger, Trigger::ALL, Trigger::label);
                log_slider(ui, "Window (free / zero crossing)", &mut o.window_ms, 0.5..=2000.0, " ms");
                ui.label("Cycles (pitch tracking)");
                ui.add(egui::Slider::new(&mut o.cycles, 1..=64));
                ui.end_row();
                log_slider(ui, "Beats (beat sync)", &mut o.beats, 0.0625..=16.0, "");
                check(ui, "Auto gain", &mut o.auto_gain);
                slider(ui, "Gain", &mut o.gain_db, -12.0..=48.0, " dB");
                ui.label("Persistence");
                ui.add(egui::Slider::new(&mut o.persistence, 0..=32).suffix(" frames"));
                ui.end_row();
                check(ui, "Fill", &mut o.fill);
                check(ui, "Show detected pitch", &mut o.show_pitch);
                check(ui, "Time grid", &mut o.ms_grid);
                check(ui, "Sidechain layer", &mut o.sidechain_layer);
                check(ui, "Other instances as layers", &mut o.instance_layers);
                slider(ui, "Layer offset", &mut o.layer_offset_ms, -50.0..=50.0, " ms");
            });
        }
        SettingsTab::Stereo => {
            let st = &mut s.stereo;
            grid(ui, "st", |ui| {
                combo(ui, "Mode", &mut st.mode, StereoMode::ALL, StereoMode::label);
                combo(ui, "Coloring", &mut st.color, StereoColor::ALL, StereoColor::label);
                log_slider(ui, "Window", &mut st.window_ms, 5.0..=500.0, " ms");
                slider(ui, "Dot size", &mut st.point_size, 0.5..=5.0, " px");
                check(ui, "Auto gain", &mut st.auto_gain);
                check(ui, "Correlation meter", &mut st.show_correlation);
                check(ui, "Balance meter", &mut st.show_balance);
                check(ui, "Per-band correlation (low / mid / high)", &mut st.band_correlation);
                check(ui, "Correlation history", &mut st.correlation_history);
            });
        }
        SettingsTab::Loudness => {
            let l = &mut s.loudness;
            grid(ui, "ld", |ui| {
                check(ui, "Numeric readout", &mut l.show_readout);
                check(ui, "Peak / RMS bars", &mut l.show_peak_bars);
                check(ui, "LUFS bars", &mut l.show_lufs_bars);
                check(ui, "Horizontal bars", &mut l.horizontal);
                combo(ui, "RMS", &mut l.rms_mode, RmsMode::ALL, RmsMode::label);
                log_slider(ui, "Custom RMS window", &mut l.rms_custom_ms, 10.0..=5000.0, " ms");
                check(ui, "RMS +3 dB (AES-17, sine reads as peak)", &mut l.rms_plus3);
                combo(ui, "Scale", &mut l.scale, MeterScale::ALL, MeterScale::label);
                slider(ui, "Meter floor", &mut l.meter_min_db, -120.0..=-24.0, " dB");
                slider(ui, "Target", &mut l.target_lufs, -40.0..=-5.0, " LUFS");
                slider(ui, "Peak hold", &mut l.peak_hold_s, 0.0..=10.0, " s");
                check(ui, "Crest factor", &mut l.show_crest);
                check(ui, "PSR / PLR", &mut l.show_psr_plr);
                check(ui, "Reset when playback starts", &mut l.reset_on_play);
                check(ui, "Pause when transport stops", &mut l.pause_when_stopped);
            });
            if ui.button("Reset measurement").clicked() {
                src.loudness.request_reset();
                viz.analyzer.levels.reset();
            }
        }
        SettingsTab::Vu => {
            let v = &mut s.vu;
            grid(ui, "vu", |ui| {
                combo(ui, "Type", &mut v.kind, VuKind::ALL, VuKind::label);
                combo(ui, "Channel", &mut v.channel, VuChannel::ALL, VuChannel::label);
                slider(ui, "Calibration (0 VU / TEST)", &mut v.calibration_dbfs, -40.0..=0.0, " dBFS");
                slider(ui, "Peak LED", &mut v.peak_dbfs, -24.0..=0.0, " dBFS");
                slider(ui, "Clip indicator", &mut v.clip_dbfs, -6.0..=0.0, " dBFS");
            });
            ui.label(
                RichText::new(
                    "VU uses IEC 60268-17 ballistics (300 ms, ~1.5% overshoot). PPMs follow IEC 60268-10: \
                     BBC and EBU type IIb (10 ms burst -2 dB), DIN type I (10 ms burst -1 dB), Nordic type I (5 ms burst -1 dB).",
                )
                .weak()
                .size(11.0),
            );
        }
        SettingsTab::Tuner => {
            let t = &mut s.tuner;
            grid(ui, "tu", |ui| {
                combo(ui, "Signal", &mut t.signal, Signal::ALL, Signal::label);
                slider(ui, "Reference A4", &mut t.a4_hz, 400.0..=480.0, " Hz");
                check(ui, "Pitch history", &mut t.show_history);
            });
        }
        SettingsTab::History => {
            let h = &mut s.history;
            grid(ui, "hi", |ui| {
                log_slider(ui, "Time span", &mut h.span_s, 10.0..=10_800.0, " s");
                slider(ui, "Floor", &mut h.min_db, -80.0..=-20.0, " LUFS");
                slider(ui, "Ceiling", &mut h.max_db, -30.0..=6.0, " LUFS");
                check(ui, "Momentary", &mut h.show_momentary);
                check(ui, "Short-term", &mut h.show_short_term);
                check(ui, "Integrated", &mut h.show_integrated);
            });
            ui.label(RichText::new("The log keeps the last 3 hours at 10 values per second.").weak().size(11.0));
        }
        SettingsTab::Report => {
            heading(ui, "Platforms");
            let mut remove = None;
            egui::Grid::new("platforms").num_columns(5).spacing(vec2(8.0, 4.0)).show(ui, |ui| {
                ui.label("Name");
                ui.label("Target LUFS");
                ui.label("Peak limit");
                ui.label("Turns up");
                ui.label("");
                ui.end_row();
                for (i, p) in s.report.platforms.iter_mut().enumerate() {
                    ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(140.0));
                    ui.add(egui::DragValue::new(&mut p.target_lufs).range(-40.0..=0.0).speed(0.1));
                    ui.add(egui::DragValue::new(&mut p.true_peak_limit).range(-10.0..=0.0).speed(0.1));
                    ui.checkbox(&mut p.boosts, "");
                    if ui.small_button("x").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = remove {
                s.report.platforms.remove(i);
            }
            ui.horizontal(|ui| {
                if ui.button("Add platform").clicked() {
                    s.report.platforms.push(Platform { name: "Custom".into(), target_lufs: -14.0, true_peak_limit: -1.0, boosts: false });
                }
                if ui.button("Restore defaults").clicked() {
                    s.report.platforms = ReportSettings::default().platforms;
                }
            });
        }
        SettingsTab::Instances => instances(viz, ui, s),
        SettingsTab::Host => host.settings_tab(ui, s),
    }
}

fn general(viz: &mut Viz, ui: &mut Ui, s: &mut VizSettings, src: &SourceShared, env: &EnvInfo) {
    let g = &mut s.general;
    grid(ui, "gen", |ui| {
        slider(ui, "Interface zoom", &mut g.zoom, 0.5..=3.0, "x");
        ui.label("Frame rate");
        egui::ComboBox::from_id_salt("fps")
            .selected_text(if g.fps_limit <= 0.0 { "Display (vsync)".to_owned() } else { format!("{:.0} fps", g.fps_limit) })
            .width(170.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut g.fps_limit, 0.0, "Display (vsync)");
                for f in [24.0f32, 30.0, 60.0, 90.0, 120.0, 144.0, 240.0] {
                    ui.selectable_value(&mut g.fps_limit, f, format!("{f:.0} fps"));
                }
            });
        ui.end_row();
        check(ui, "Smooth motion", &mut g.smooth_motion);
        check(ui, "Toolbar (T)", &mut g.show_toolbar);
        check(ui, "Hover readouts", &mut g.hover_readouts);
        check(ui, "Performance overlay (P)", &mut g.show_perf);
        check(ui, "Link waveform and spectrogram time spans", &mut g.link_time_spans);
        slider(ui, "Input trim (display only)", &mut g.input_trim_db, -24.0..=24.0, " dB");
        check(ui, "Clip buffer (drag recent audio out)", &mut g.clip_buffer);
        slider(ui, "Clip length", &mut g.clip_seconds, 5.0..=120.0, " s");
    });
    if ui.button("Open recordings folder").clicked() {
        let dir = recorder::output_dir();
        let _ = std::fs::create_dir_all(&dir);
        dragout::reveal(&dir);
    }

    heading(ui, "This instance");
    grid(ui, "inst", |ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut g.instance_name).hint_text("e.g. Kick, Bass, Master").desired_width(170.0));
        ui.end_row();
        ui.label("Color");
        ui.color_edit_button_srgba(&mut g.instance_color);
        ui.end_row();
    });
    ui.label(RichText::new("Other Graticule instances in the same host can overlay this one by name and color.").weak().size(11.0));

    if env.can_monitor {
        heading(ui, "Monitoring (changes the plugin output, not saved)");
        let mon = &src.monitor;
        grid(ui, "mon", |ui| {
            let mut mode = mon.mode();
            combo(ui, "Listen", &mut mode, ListenMode::ALL, ListenMode::label);
            if mode != mon.mode() {
                mon.set_mode(mode);
            }
            let mut gain_on = mon.gain_enabled.load(Ordering::Relaxed);
            ui.label("");
            if ui.checkbox(&mut gain_on, "Output gain (loudness-matched preview)").changed() {
                mon.gain_enabled.store(gain_on, Ordering::Relaxed);
            }
            ui.end_row();
            let mut gain = mon.gain_db.load(Ordering::Relaxed);
            ui.label("Gain");
            if ui.add(egui::Slider::new(&mut gain, -30.0..=12.0).suffix(" dB")).changed() {
                mon.gain_db.store(gain, Ordering::Relaxed);
            }
            ui.end_row();
            let mut q = mon.audition_q.load(Ordering::Relaxed);
            ui.label("Band audition Q");
            if ui.add(egui::Slider::new(&mut q, 0.5..=30.0).logarithmic(true)).changed() {
                mon.audition_q.store(q, Ordering::Relaxed);
            }
            ui.end_row();
        });
        ui.label(RichText::new("Alt+drag on the spectrum to solo a frequency band.").weak().size(11.0));
    }

    heading(ui, "OSC output");
    let o = &mut g.osc;
    grid(ui, "osc", |ui| {
        check(ui, "Send meter values over OSC", &mut o.enabled);
        ui.label("Host");
        ui.add(egui::TextEdit::singleline(&mut o.host).desired_width(170.0));
        ui.end_row();
        ui.label("Port");
        ui.add(egui::DragValue::new(&mut o.port).range(1..=65535));
        ui.end_row();
        slider(ui, "Rate", &mut o.rate_hz, 1.0..=120.0, " Hz");
    });
    if let Some(n) = viz.osc_sent() {
        ui.label(RichText::new(format!("{n} messages sent")).weak().size(11.0));
    }
    ui.label(
        RichText::new("Addresses under /graticule[/name]: /lufs/momentary, /lufs/short_term, /lufs/integrated, /lufs/range, /true_peak, /peak/left, /peak/right, /rms/left, /rms/right, /correlation, /playing")
            .weak()
            .size(11.0),
    );
    if env.host == HostKind::Plugin {
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Running as {} plugin.", env.plugin_name)).weak().size(11.0));
    }
}

fn layout(ui: &mut Ui, s: &mut VizSettings) {
    let l = &mut s.layout;
    grid(ui, "lay", |ui| {
        combo(ui, "Layout", &mut l.kind, LayoutKind::ALL, LayoutKind::label);
    });
    match l.kind {
        LayoutKind::Studio => grid(ui, "studio", |ui| {
            module_combo(ui, "Top", &mut l.studio_top);
            module_combo(ui, "Main", &mut l.studio_main);
            module_combo(ui, "Side", &mut l.studio_side);
            module_combo(ui, "Right", &mut l.studio_right);
            slider(ui, "Top height", &mut l.studio_top_weight, 0.1..=0.9, "");
            slider(ui, "Right width", &mut l.studio_right_width, 60.0..=600.0, " px");
        }),
        LayoutKind::Quad => grid(ui, "quad", |ui| {
            for (i, name) in ["Top left", "Top right", "Bottom left", "Bottom right"].iter().enumerate() {
                module_combo(ui, name, &mut l.quad[i]);
            }
            check(ui, "Loudness column on the right", &mut l.quad_loudness_overlay);
        }),
        LayoutKind::Horizontal | LayoutKind::Vertical => {
            let mut remove = None;
            let mut swap = None;
            let n = l.bar.len();
            egui::Grid::new("bar").num_columns(4).spacing(vec2(8.0, 4.0)).show(ui, |ui| {
                for (i, slot) in l.bar.iter_mut().enumerate() {
                    egui::ComboBox::from_id_salt(("bar-m", i)).selected_text(slot.module.label()).width(130.0).show_ui(ui, |ui| {
                        for &m in ModuleKind::ALL {
                            ui.selectable_value(&mut slot.module, m, m.label());
                        }
                    });
                    ui.add(egui::Slider::new(&mut slot.weight, 0.1..=5.0).text("size"));
                    ui.horizontal(|ui| {
                        if i > 0 && ui.small_button("^").clicked() {
                            swap = Some(i - 1);
                        }
                        if i + 1 < n && ui.small_button("v").clicked() {
                            swap = Some(i);
                        }
                    });
                    if n > 1 && ui.small_button("x").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            if let Some(i) = swap {
                l.bar.swap(i, i + 1);
            }
            if let Some(i) = remove {
                l.bar.remove(i);
            }
            if ui.button("Add module").clicked() {
                l.bar.push(Slot { module: ModuleKind::Spectrum, weight: 1.0 });
            }
        }
        LayoutKind::Grid => {
            grid(ui, "gridsize", |ui| {
                ui.label("Columns");
                ui.add(egui::Slider::new(&mut l.grid_cols, 1..=6));
                ui.end_row();
                ui.label("Rows");
                ui.add(egui::Slider::new(&mut l.grid_rows, 1..=6));
                ui.end_row();
            });
            let cols = l.grid_cols.clamp(1, 6);
            l.grid.resize(cols * l.grid_rows.clamp(1, 6), None);
            egui::Grid::new("gridcells").num_columns(cols).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                for (i, cell) in l.grid.iter_mut().enumerate() {
                    egui::ComboBox::from_id_salt(("cell", i))
                        .selected_text(cell.map(|m| m.label()).unwrap_or("Empty"))
                        .width(100.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(cell, None, "Empty");
                            for &m in ModuleKind::ALL {
                                ui.selectable_value(cell, Some(m), m.label());
                            }
                        });
                    if (i + 1) % cols == 0 {
                        ui.end_row();
                    }
                }
            });
        }
        LayoutKind::Single => grid(ui, "single", |ui| module_combo(ui, "Module", &mut l.single)),
    }
    if !l.popped_out.is_empty() {
        heading(ui, "Popped out");
        let mut back = None;
        for m in &l.popped_out {
            ui.horizontal(|ui| {
                ui.label(m.label());
                if ui.small_button("Return to layout").clicked() {
                    back = Some(*m);
                }
            });
        }
        if let Some(m) = back {
            l.popped_out.retain(|&x| x != m);
        }
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new("Right-click any module to replace it, double-click to maximize, Ctrl+click to freeze, ^ to pop out. Drag the gaps between modules to resize.")
            .weak()
            .size(11.0),
    );
}

fn spectrum(viz: &mut Viz, ui: &mut Ui, s: &mut VizSettings) {
    let sp = &mut s.spectrum;
    heading(ui, "Analysis");
    grid(ui, "sp-a", |ui| {
        combo(ui, "Channels", &mut sp.channels, ChannelMode::ALL, ChannelMode::label);
        fft_combo(ui, "FFT size", &mut sp.fft_size, &[1024, 2048, 4096, 8192, 16384, 32768, 65536]);
        check(ui, "Multi-resolution (fast highs, detailed lows)", &mut sp.multi_resolution);
        combo(ui, "Window", &mut sp.window, WindowKind::ALL, WindowKind::label);
        slider(ui, "Slope", &mut sp.slope, -3.0..=9.0, " dB/oct");
        slider(ui, "Attack", &mut sp.attack_ms, 0.0..=500.0, " ms");
        log_slider(ui, "Release", &mut sp.release_db_s, 3.0..=600.0, " dB/s");
        ui.label("Smoothing");
        egui::ComboBox::from_id_salt("sp-smooth")
            .selected_text(if sp.smoothing <= 0.0 { "Off".to_owned() } else { format!("1/{:.0} octave", 1.0 / sp.smoothing) })
            .width(170.0)
            .show_ui(ui, |ui| {
                for (v, l) in [
                    (0.0f32, "Off"),
                    (1.0 / 48.0, "1/48 octave"),
                    (1.0 / 24.0, "1/24 octave"),
                    (1.0 / 12.0, "1/12 octave"),
                    (1.0 / 6.0, "1/6 octave"),
                    (1.0 / 3.0, "1/3 octave"),
                    (1.0, "1 octave"),
                ] {
                    ui.selectable_value(&mut sp.smoothing, v, l);
                }
            });
        ui.end_row();
    });
    heading(ui, "Display");
    grid(ui, "sp-d", |ui| {
        combo(ui, "Style", &mut sp.style, SpectrumStyle::ALL, SpectrumStyle::label);
        combo(ui, "Bar bands", &mut sp.bar_bands, BarBands::ALL, BarBands::label);
        combo(ui, "Frequency scale", &mut sp.freq_scale, FreqScale::ALL, FreqScale::label);
        log_slider(ui, "Lowest frequency", &mut sp.min_freq, 5.0..=1000.0, " Hz");
        log_slider(ui, "Highest frequency", &mut sp.max_freq, 1000.0..=24000.0, " Hz");
        slider(ui, "Floor", &mut sp.min_db, -160.0..=-20.0, " dB");
        slider(ui, "Ceiling", &mut sp.max_db, -60.0..=24.0, " dB");
        slider(ui, "Fill opacity", &mut sp.fill_alpha, 0.0..=1.0, "");
        check(ui, "Peak hold", &mut sp.peak_hold);
        slider(ui, "Peak release", &mut sp.peak_release_db_s, 0.0..=60.0, " dB/s");
        check(ui, "Long-term average", &mut sp.average);
        log_slider(ui, "Average time", &mut sp.average_s, 1.0..=120.0, " s");
        check(ui, "Peak frequency readout", &mut sp.peak_readout);
        check(ui, "Piano keyboard", &mut sp.piano);
        check(ui, "Side (width) overlay", &mut sp.width_overlay);
        check(ui, "Threshold highlight", &mut sp.threshold_enabled);
        slider(ui, "Threshold", &mut sp.threshold_db, -120.0..=0.0, " dB");
    });
    heading(ui, "Overlays");
    grid(ui, "sp-o", |ui| {
        check(ui, "Sidechain input", &mut sp.sidechain_overlay);
        check(ui, "Other instances", &mut sp.instance_overlay);
        check(ui, "Masking highlight", &mut sp.masking);
        slider(ui, "Masking range", &mut sp.masking_range_db, 1.0..=24.0, " dB");
    });
    heading(ui, "Color map (color-map and bar styles)");
    editors::color_map_editor(ui, "sp-map", &mut sp.color_map, &mut viz.st);

    heading(ui, "Target curve");
    match &mut sp.target {
        Some(t) => {
            ui.horizontal(|ui| {
                ui.color_edit_button_srgba(&mut t.color);
                ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(140.0));
            });
            grid(ui, "sp-t", |ui| {
                check(ui, "Show target", &mut sp.show_target);
                check(ui, "Align level to the signal automatically", &mut sp.target_align);
                slider(ui, "Offset", &mut sp.target_offset_db, -24.0..=24.0, " dB");
                check(ui, "Show difference to target", &mut sp.target_difference);
            });
            if ui.button("Clear target").clicked() {
                sp.target = None;
            }
        }
        None => {
            ui.label(RichText::new("Right-click the spectrum to capture a target or load one from a reference track.").weak().size(11.0));
        }
    }

    if !sp.snapshots.is_empty() {
        heading(ui, "Snapshots");
        let mut remove = None;
        for (i, c) in sp.snapshots.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.checkbox(&mut c.visible, "");
                ui.color_edit_button_srgba(&mut c.color);
                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(140.0));
                if ui.small_button("x").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            sp.snapshots.remove(i);
        }
    }

    heading(ui, "Reference lines");
    let mut remove = None;
    for (i, f) in sp.ref_lines.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(f).range(5.0..=24000.0).speed(1.0).suffix(" Hz"));
            if ui.small_button("x").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        sp.ref_lines.remove(i);
    }
    ui.horizontal(|ui| {
        ui.add(egui::DragValue::new(&mut viz.st.new_ref_line).range(5.0..=24000.0).speed(1.0).suffix(" Hz"));
        if ui.button("Add line").clicked() {
            sp.ref_lines.push(viz.st.new_ref_line);
        }
    });
}

fn instances(viz: &mut Viz, ui: &mut Ui, s: &mut VizSettings) {
    ui.label(
        RichText::new(
            "Graticule instances loaded in the same host process share their audio. Enable an instance to overlay it on \
             the spectrum and oscilloscope of this one (for masking checks, kick vs. bass, etc.).",
        )
        .weak()
        .size(11.0),
    );
    ui.add_space(4.0);
    if viz.analyzer.peers.is_empty() {
        ui.label("No other instances found.");
    }
    for p in viz.analyzer.peers.iter_mut() {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2.0, p.color);
            ui.checkbox(&mut p.enabled, &p.name);
            let active = p.peer.is_active();
            ui.label(RichText::new(if active { "active" } else { "silent / stopped" }).weak().size(11.0));
        });
    }
    ui.add_space(6.0);
    grid(ui, "inst-o", |ui| {
        check(ui, "Show on spectrum", &mut s.spectrum.instance_overlay);
        check(ui, "Show on oscilloscope", &mut s.scope.instance_layers);
    });
}

fn shortcut_rows(host: &dyn HostUi) -> Vec<(&'static str, &'static str)> {
    let mut rows = vec![
        ("S", "Settings"),
        ("Ctrl+S", "Save the current preset"),
        ("R", "Reset loudness, peaks and clip lights"),
        ("H", "Reset peak holds"),
        ("C", "Clear clip indicators"),
        ("F", "Freeze / unfreeze everything"),
        ("Ctrl+click", "Freeze one module"),
        ("Double-click", "Maximize a module"),
        ("Right-click", "Module menu (style, channels, replace...)"),
        ("1 - 6", "Studio, Quad, Horizontal, Vertical, Grid, Single"),
        ("Tab / Shift+Tab", "Next / previous module (Single layout)"),
        ("T", "Show / hide toolbar"),
        ("P", "Performance overlay"),
        ("D", "Dim / full brightness"),
    ];
    if host.supports(HostCapability::Fullscreen) {
        rows.push(("F11", "Fullscreen"));
    }
    if host.supports(HostCapability::Screenshot) {
        rows.push(("F12", "Screenshot to file and clipboard"));
    }
    if host.supports(HostCapability::AlwaysOnTop) {
        rows.push(("F10", "Always on top"));
    }
    if host.supports(HostCapability::Fullscreen) {
        rows.push(("F9", "Borderless window; Alt+drag moves it"));
        rows.push(("Ctrl+N", "New window with its own profile"));
    }
    rows.extend([
        ("Esc", "Close settings, restore layout, unfreeze"),
        ("Alt+drag", "Listen to a frequency band (spectrum, plugin)"),
        ("Scroll", "Zoom time (oscilloscope, history)"),
        ("F1 / K / ?", "This list"),
    ]);
    rows
}

pub fn shortcuts_window(ctx: &egui::Context, open: &mut bool, host: &dyn HostUi) {
    egui::Window::new("Keyboard shortcuts").id(egui::Id::new("mb-shortcuts")).open(open).resizable(false).collapsible(false).show(
        ctx,
        |ui| {
            egui::Grid::new("keys").num_columns(2).spacing(vec2(18.0, 4.0)).striped(true).show(ui, |ui| {
                for (k, d) in shortcut_rows(host) {
                    ui.label(RichText::new(k).monospace().strong());
                    ui.label(d);
                    ui.end_row();
                }
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::NoHost;

    struct SomeHost(Vec<HostCapability>);

    impl HostUi for SomeHost {
        fn supports(&self, capability: HostCapability) -> bool {
            self.0.contains(&capability)
        }
    }

    fn keys(host: &dyn HostUi) -> Vec<&'static str> {
        shortcut_rows(host).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn shortcut_rows_only_include_supported_host_actions() {
        let none = keys(&NoHost);
        for hidden in ["F11", "F12", "F10", "F9", "Ctrl+N"] {
            assert!(!none.contains(&hidden), "{hidden} shown without host support");
        }
        assert!(none.contains(&"S"));
        assert!(none.contains(&"F1 / K / ?"));

        let app = keys(&SomeHost(vec![HostCapability::Fullscreen, HostCapability::Screenshot, HostCapability::AlwaysOnTop]));
        for shown in ["F11", "F12", "F10", "F9", "Ctrl+N"] {
            assert!(app.contains(&shown), "{shown} missing from app shortcut list");
        }

        let screenshot_only = keys(&SomeHost(vec![HostCapability::Screenshot]));
        assert!(screenshot_only.contains(&"F12"));
        assert!(!screenshot_only.contains(&"F11"));
        assert!(!screenshot_only.contains(&"F10"));
    }

    #[test]
    fn module_tabs_cover_every_module() {
        for &m in ModuleKind::ALL {
            let tab = tab_for(m);
            assert_ne!(tab, SettingsTab::General);
            assert!(SettingsTab::ALL.contains(&tab));
        }
    }
}
