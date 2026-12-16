//! The complete Graticule interface. Hosts (plugin editor, standalone app) call [`Viz::ui`] once
//! per frame with the persisted settings and the audio source.

pub mod draw;
mod editors;
mod layout;
mod meters;
mod scope;
mod settings_ui;
mod spectrogram;
mod spectrum;
mod stereo;
pub mod style;
mod waveform;

use crate::analysis::Analyzer;
use crate::net::{OscConfig, OscSender};
use crate::settings::{LayoutKind, ListenMode, ModuleKind, VizSettings};
use crate::tap::{SourceShared, FLAG_PAUSE_WHEN_STOPPED, FLAG_RESET_ON_PLAY};
use crate::theme::{ColorMap, FontChoice, LogoStyle, PanelStyle, Skin, Theme};
use crate::tools::offline::{FileReport, Job};
use crate::tools::{dragout, presets, recorder};
use draw::Pal;
use egui::{vec2, Align, Color32, Key, Layout, Rect, RichText, Ui, UiBuilder};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub use settings_ui::SettingsTab;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKind {
    Plugin,
    App,
}

/// What the host can do; passed every frame.
#[derive(Clone, Debug)]
pub struct EnvInfo {
    pub host: HostKind,
    /// Listen modes / audition / normalized playback change the plugin output.
    pub can_monitor: bool,
    /// The host shows popped-out modules in native windows (otherwise floating panels).
    pub native_popouts: bool,
    pub source_label: String,
    pub plugin_name: String,
}

/// Host-specific additions to the interface.
pub trait HostUi {
    fn toolbar(&mut self, _ui: &mut Ui) {}
    fn settings_tab_name(&self) -> Option<&'static str> {
        None
    }
    fn settings_tab(&mut self, _ui: &mut Ui, _s: &mut VizSettings) {}
}

pub struct NoHost;
impl HostUi for NoHost {}

/// Requests for the host.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    ToggleFullscreen,
    Screenshot,
    ToggleAlwaysOnTop,
}

/// Transient interface state (never persisted).
pub struct UiState {
    pub show_settings: bool,
    pub settings_tab: SettingsTab,
    pub frozen: Vec<ModuleKind>,
    pub maximized: Option<ModuleKind>,
    pub status: Option<(String, Instant)>,
    pub offline: Option<Job>,
    pub offline_report: Option<FileReport>,
    pub preset_name: String,
    pub presets: Vec<String>,
    pub custom_themes: Vec<Theme>,
    pub custom_maps: Vec<ColorMap>,
    pub show_shortcuts: bool,
    pub host_requests: Vec<HostRequest>,
    pub audition: bool,
    pub toolbar_peek: bool,
    pub snapshot_count: usize,
    pub map_edit: usize,
    pub new_ref_line: f32,
    pub drag_error: Option<String>,
    /// Picking a style also picks its colors, and picking a theme also picks its style.
    pub link_look: bool,
}

impl UiState {
    pub fn toast(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    pub fn is_frozen(&self, m: ModuleKind) -> bool {
        self.frozen.contains(&m)
    }

    pub fn toggle_freeze(&mut self, m: ModuleKind) {
        if let Some(i) = self.frozen.iter().position(|&f| f == m) {
            self.frozen.remove(i);
        } else {
            self.frozen.push(m);
        }
    }
}

/// Everything a module needs to draw itself.
pub struct ModuleCtx<'a> {
    pub an: &'a mut Analyzer,
    pub s: &'a mut VizSettings,
    pub pal: &'a Pal,
    pub src: &'a SourceShared,
    pub env: &'a EnvInfo,
    pub st: &'a mut UiState,
    pub module: ModuleKind,
}

impl ModuleCtx<'_> {
    pub fn frozen(&self) -> bool {
        self.st.frozen.contains(&self.module)
    }

    pub fn hover_enabled(&self) -> bool {
        self.s.general.hover_readouts
    }
}

pub struct Viz {
    pub analyzer: Analyzer,
    pub st: UiState,
    osc: Option<OscSender>,
    last_analysis: Option<Instant>,
    style_key: Option<(Theme, f32)>,
    synced_settings: bool,
    font_key: Option<[FontChoice; 4]>,
    font_pass: u64,
    fonts_ok: bool,
    time: f32,
}

impl Default for Viz {
    fn default() -> Self {
        Self::new()
    }
}

impl Viz {
    pub fn new() -> Self {
        Self {
            analyzer: Analyzer::new(),
            st: UiState {
                show_settings: false,
                settings_tab: SettingsTab::General,
                frozen: Vec::new(),
                maximized: None,
                status: None,
                offline: None,
                offline_report: None,
                preset_name: String::new(),
                presets: presets::list_presets(),
                custom_themes: presets::load_custom_themes(),
                custom_maps: presets::load_custom_maps(),
                show_shortcuts: false,
                host_requests: Vec::new(),
                audition: false,
                toolbar_peek: false,
                snapshot_count: 0,
                map_edit: 0,
                new_ref_line: 1000.0,
                drag_error: None,
                link_look: true,
            },
            osc: None,
            last_analysis: None,
            style_key: None,
            synced_settings: false,
            font_key: None,
            font_pass: 0,
            fonts_ok: false,
            time: 0.0,
        }
    }

    /// Call when the window opens.
    pub fn on_open(&mut self, src: &SourceShared) {
        self.analyzer.flush(src);
        self.style_key = None;
        self.font_key = None;
    }

    pub fn set_own_peer(&mut self, id: Option<u64>) {
        self.analyzer.own_peer = id;
    }

    fn apply_style(&mut self, ctx: &egui::Context, s: &VizSettings) {
        let fonts = s.theme.look.fonts();
        self.fonts_ok = style::has_named_families(ctx);
        let pass = ctx.cumulative_pass_nr();
        let stale = !self.fonts_ok && pass > self.font_pass + 2;
        if self.font_key != Some(fonts) || stale {
            ctx.set_fonts(style::definitions(fonts));
            self.font_key = Some(fonts);
            self.font_pass = pass;
        }
        let key = (s.theme.clone(), s.general.zoom);
        if self.style_key.as_ref() == Some(&key) {
            return;
        }
        let pal = Pal::new(&s.theme);
        let mut v = if pal.light { egui::Visuals::light() } else { egui::Visuals::dark() };
        v.panel_fill = pal.bg;
        v.window_fill = pal.panel;
        v.extreme_bg_color = draw::mix(pal.bg, Color32::BLACK, if pal.light { 0.0 } else { 0.3 });
        v.faint_bg_color = pal.panel;
        v.window_stroke = draw::stroke(1.0, pal.border);
        v.selection.bg_fill = draw::with_alpha(pal.primary, 0.45);
        v.hyperlink_color = pal.primary;
        v.widgets.noninteractive.bg_stroke = draw::stroke(1.0, pal.border);
        v.widgets.noninteractive.fg_stroke = draw::stroke(1.0, pal.text);
        // The theme's own grid color, unaffected by the look's grid opacity.
        let grid_strong = draw::scale_color(s.theme.grid_strong, pal.brightness);
        v.widgets.inactive.weak_bg_fill = draw::mix(pal.panel, grid_strong, 0.6);
        v.widgets.inactive.bg_fill = draw::mix(pal.panel, grid_strong, 0.6);
        v.widgets.hovered.weak_bg_fill = grid_strong;
        v.widgets.active.weak_bg_fill = draw::with_alpha(pal.primary, 0.5);
        v.window_corner_radius = egui::CornerRadius::same(pal.rounding.round() as u8);
        skin_visuals(&mut v, &pal);
        ctx.set_visuals(v);
        ctx.style_mut(|style| {
            style.spacing.item_spacing = vec2(6.0, 4.0);
            style.spacing.slider_width = 150.0;
            style.spacing.combo_width = 120.0;
            style.interaction.tooltip_delay = 0.4;
            if pal.look.panel != PanelStyle::Flat {
                style.spacing.button_padding = vec2(7.0, 2.0);
            }
        });
        ctx.set_zoom_factor(s.general.zoom.clamp(0.5, 3.0));
        self.style_key = Some(key);
    }

    /// Theme colors plus the frame-dependent bits (fonts, time) for drawing.
    pub fn pal(&self, theme: &Theme) -> Pal {
        let mut p = Pal::new(theme);
        p.fonts = self.fonts_ok;
        p.time = self.time;
        p
    }
    /// Pushes settings that the audio thread needs.
    fn sync_tap(&mut self, s: &VizSettings, src: &SourceShared) {
        src.trim_db.store(s.general.input_trim_db, Ordering::Relaxed);
        src.set_flag(FLAG_PAUSE_WHEN_STOPPED, s.loudness.pause_when_stopped);
        src.set_flag(FLAG_RESET_ON_PLAY, s.loudness.reset_on_play);
        let o = &s.general.osc;
        let name = s.general.instance_name.trim();
        let prefix = if name.is_empty() {
            "/graticule".to_owned()
        } else {
            format!("/graticule/{}", name.replace([' ', '/', '#', '*', ',', '?', '[', ']', '{', '}'], "_"))
        };
        let cfg = OscConfig {
            enabled: o.enabled,
            host: o.host.clone(),
            port: o.port,
            rate_hz: o.rate_hz,
            prefix,
        };
        if o.enabled && self.osc.is_none() {
            self.osc = Some(OscSender::start(cfg.clone()));
        }
        if let Some(osc) = &self.osc {
            if let Ok(mut c) = osc.config.lock() {
                if *c != cfg {
                    *c = cfg;
                }
            }
        }
        self.synced_settings = true;
    }

    /// Attach the OSC sender to a source (so it runs even while the editor is closed, the host
    /// can keep the `Viz` alive).
    pub fn osc_source(&mut self, src: &Arc<SourceShared>) {
        if let Some(osc) = &self.osc {
            if let Ok(mut s) = osc.source.lock() {
                if s.as_ref().map(|x| !Arc::ptr_eq(x, src)).unwrap_or(true) {
                    *s = Some(src.clone());
                }
            }
        }
    }

    pub fn osc_sent(&self) -> Option<u32> {
        self.osc.as_ref().map(|o| o.sent.load(Ordering::Relaxed))
    }

    /// Modules that need analysis this frame.
    pub fn visible_modules(&self, s: &VizSettings) -> Vec<ModuleKind> {
        if let Some(m) = self.st.maximized {
            let mut v = vec![m];
            v.extend(s.layout.popped_out.iter().copied());
            return v;
        }
        let mut v = s.layout_modules();
        if s.layout.kind == LayoutKind::Single {
            v = vec![s.layout.single];
            v.extend(s.layout.popped_out.iter().copied());
        }
        v
    }

    fn shortcuts(&mut self, ctx: &egui::Context, s: &mut VizSettings, src: &SourceShared) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (pressed, mods) = ctx.input(|i| {
            let keys = [
                Key::S, Key::R, Key::F, Key::T, Key::P, Key::H, Key::C, Key::D, Key::Escape, Key::F1,
                Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Tab, Key::F11,
                Key::K, Key::Questionmark,
            ];
            (keys.iter().copied().filter(|k| i.key_pressed(*k)).collect::<Vec<_>>(), i.modifiers)
        });
        for k in pressed {
            match k {
                Key::S if mods.command => {
                    let name = if self.st.preset_name.is_empty() { "Default".to_owned() } else { self.st.preset_name.clone() };
                    match presets::save_preset(&name, s) {
                        Ok(()) => {
                            self.st.presets = presets::list_presets();
                            self.st.toast(format!("Saved preset \"{name}\""));
                        }
                        Err(e) => self.st.toast(e),
                    }
                }
                Key::S => self.st.show_settings = !self.st.show_settings,
                Key::R => {
                    src.loudness.request_reset();
                    self.analyzer.levels.reset();
                    self.analyzer.spectrum.reset_peaks();
                    self.st.toast("Loudness and peaks reset");
                }
                Key::F => {
                    if self.st.frozen.is_empty() {
                        self.st.frozen = ModuleKind::ALL.to_vec();
                    } else {
                        self.st.frozen.clear();
                    }
                }
                Key::T => s.general.show_toolbar = !s.general.show_toolbar,
                Key::P => s.general.show_perf = !s.general.show_perf,
                Key::H => {
                    self.analyzer.spectrum.reset_peaks();
                    self.analyzer.levels.reset();
                }
                Key::C => {
                    self.analyzer.levels.clipped = [false; 2];
                    src.clear_clips.store(true, Ordering::Relaxed);
                }
                Key::D => s.theme.brightness = if s.theme.brightness < 0.99 { 1.0 } else { 0.45 },
                Key::Escape => {
                    if self.st.show_settings {
                        self.st.show_settings = false;
                    } else if self.st.maximized.is_some() {
                        self.st.maximized = None;
                    } else {
                        self.st.frozen.clear();
                    }
                }
                Key::F1 | Key::Questionmark | Key::K => self.st.show_shortcuts = !self.st.show_shortcuts,
                Key::Num1 => s.layout.kind = LayoutKind::Studio,
                Key::Num2 => s.layout.kind = LayoutKind::Quad,
                Key::Num3 => s.layout.kind = LayoutKind::Horizontal,
                Key::Num4 => s.layout.kind = LayoutKind::Vertical,
                Key::Num5 => s.layout.kind = LayoutKind::Grid,
                Key::Num6 => s.layout.kind = LayoutKind::Single,
                Key::Tab if s.layout.kind == LayoutKind::Single => {
                    let all = ModuleKind::ALL;
                    let i = all.iter().position(|&m| m == s.layout.single).unwrap_or(0);
                    let n = all.len();
                    s.layout.single = all[if mods.shift { (i + n - 1) % n } else { (i + 1) % n }];
                }
                Key::F11 => self.st.host_requests.push(HostRequest::ToggleFullscreen),
                _ => {}
            }
        }
    }

    /// Draws the whole interface into `ui` (the full window area).
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        s: &mut VizSettings,
        src: &Arc<SourceShared>,
        env: &EnvInfo,
        host: &mut dyn HostUi,
    ) {
        let ctx = ui.ctx().clone();
        self.time = ctx.input(|i| i.time) as f32;
        self.apply_style(&ctx, s);
        if s.general.link_time_spans {
            s.spectrogram.time_span_s = s.waveform.time_span_s;
        }
        self.sync_tap(s, src);
        self.osc_source(src);
        self.shortcuts(&ctx, s, src);
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).next());
        if let Some(path) = dropped {
            if self.st.offline.is_none() {
                self.st.toast(format!("Analyzing {}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
                self.st.offline = Some(Job::start(path));
            }
        }
        if let Some(job) = &self.st.offline {
            if let Some(r) = job.take_result() {
                match r {
                    Ok(rep) => {
                        let flag = egui::Id::new("mb-target-from-job");
                        let as_target = ctx.data_mut(|d| d.remove_temp::<bool>(flag)).unwrap_or(false);
                        if as_target && rep.spectrum.len() == crate::dsp::GRID_N {
                            s.spectrum.target = Some(crate::settings::Curve {
                                name: rep.name.clone(),
                                db: rep.spectrum.clone(),
                                visible: true,
                                color: Pal::new(&s.theme).warn,
                            });
                            s.spectrum.show_target = true;
                            self.st.toast(format!("Target set from {}", rep.name));
                        } else {
                            self.st.toast(format!("Analyzed {}", rep.name));
                        }
                        self.st.offline_report = Some(rep);
                    }
                    Err(e) => self.st.toast(format!("Analysis failed: {e}")),
                }
                self.st.offline = None;
            }
            ctx.request_repaint();
        }

        let visible = self.visible_modules(s);
        let fps = s.general.fps_limit;
        let due = fps <= 0.0
            || self
                .last_analysis
                .map(|t| t.elapsed().as_secs_f32() >= 0.92 / fps)
                .unwrap_or(true);
        if due {
            self.last_analysis = Some(Instant::now());
            self.analyzer.update(&ctx, src, s, &visible, &self.st.frozen);
        }

        let pal = self.pal(&s.theme);
        let full = ui.max_rect();
        draw::background(ui.painter(), full, &pal);
        let margin = pal.look.gap.clamp(0.0, 24.0);
        let mut body = full.shrink(margin);

        let pointer_top = ctx
            .input(|i| i.pointer.hover_pos())
            .map(|p| full.contains(p) && p.y < full.top() + 28.0)
            .unwrap_or(false);
        let show_bar = s.general.show_toolbar || pointer_top || self.st.toolbar_peek;
        if show_bar {
            let (bar, rest) = draw::split_top(body, 24.0, margin.max(3.0));
            draw::toolbar_strip(ui.painter(), bar, &pal);
            self.toolbar(ui, bar, s, src, env, host, &pal);
            if s.general.show_toolbar {
                body = rest;
            }
        }

        layout::draw_layout(self, ui, body, s, src, env, &pal);

        if !env.native_popouts {
            for m in s.layout.popped_out.clone() {
                let mut open = true;
                egui::Window::new(m.label())
                    .id(egui::Id::new(("graticule-popout", m as u8)))
                    .open(&mut open)
                    .resizable(true)
                    .default_size(vec2(420.0, 300.0))
                    .frame(egui::Frame::window(&ctx.style()).inner_margin(4.0))
                    .show(&ctx, |ui| {
                        let (rect, _) = ui.allocate_exact_size(ui.available_size().max(vec2(160.0, 100.0)), egui::Sense::hover());
                        self.module_ui(ui, rect, m, s, src, env, &pal);
                    });
                if !open {
                    s.layout.popped_out.retain(|&x| x != m);
                }
            }
        }

        if self.st.show_settings {
            settings_ui::window(self, &ctx, s, src, env, host);
        }
        if self.st.show_shortcuts {
            settings_ui::shortcuts_window(&ctx, &mut self.st.show_shortcuts);
        }
        self.overlays(ui, full, s, src, &pal);
        if s.general.fps_limit > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / s.general.fps_limit.max(1.0)));
        } else {
            ctx.request_repaint();
        }
    }

    /// Draws one module (used by the layouts and by native pop-out windows).
    #[allow(clippy::too_many_arguments)]
    pub fn module_ui(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        module: ModuleKind,
        s: &mut VizSettings,
        src: &SourceShared,
        env: &EnvInfo,
        pal: &Pal,
    ) {
        layout::module_frame(self, ui, rect, module, s, src, env, pal, None);
    }

    /// Takes requests for the host (fullscreen, screenshots, ...).
    pub fn take_host_requests(&mut self) -> Vec<HostRequest> {
        std::mem::take(&mut self.st.host_requests)
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.st.toast(msg);
    }

    #[allow(clippy::too_many_arguments)]
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        s: &mut VizSettings,
        src: &Arc<SourceShared>,
        env: &EnvInfo,
        host: &mut dyn HostUi,
        pal: &Pal,
    ) {
        let mut row = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
        row.spacing_mut().item_spacing.x = 5.0;
        row.add_space(if pal.look.panel == PanelStyle::Bezel { 4.0 } else { 2.0 });
        self.logo(&mut row, s, env, pal).on_hover_text("Graticule. Press F1 for keyboard shortcuts.");
        row.add_space(4.0);

        egui::ComboBox::from_id_salt("mb-layout")
            .width(108.0)
            .selected_text(s.layout.kind.label())
            .show_ui(&mut row, |ui| {
                for &k in LayoutKind::ALL {
                    ui.selectable_value(&mut s.layout.kind, k, k.label());
                }
            })
            .response
            .on_hover_text("Layout (keys 1-6)");
        self.style_menu(&mut row, s);
        if s.layout.kind == LayoutKind::Single {
            egui::ComboBox::from_id_salt("mb-single")
                .width(118.0)
                .selected_text(s.layout.single.label())
                .show_ui(&mut row, |ui| {
                    for &m in ModuleKind::ALL {
                        ui.selectable_value(&mut s.layout.single, m, m.label());
                    }
                })
                .response
                .on_hover_text("Module (Tab cycles)");
        }

        if !self.st.frozen.is_empty() {
            let b = row.add(egui::Button::new(RichText::new("FROZEN").size(10.5).color(Color32::BLACK)).fill(pal.warn));
            if b.on_hover_text("Click (or Esc) to unfreeze. Ctrl+click a module to freeze it.").clicked() {
                self.st.frozen.clear();
            }
        }
        if env.can_monitor && src.monitor.is_active() {
            let mut parts = Vec::new();
            let mode = src.monitor.mode();
            if mode != ListenMode::Stereo {
                parts.push(mode.label().to_owned());
            }
            if src.monitor.audition.load(Ordering::Relaxed) {
                parts.push(format!("Band {}", crate::util::fmt_freq(src.monitor.audition_freq.load(Ordering::Relaxed))));
            }
            if src.monitor.gain_enabled.load(Ordering::Relaxed) {
                parts.push(format!("{:+.1} dB", src.monitor.gain_db.load(Ordering::Relaxed)));
            }
            let b = row.add(
                egui::Button::new(RichText::new(format!("LISTEN: {}", parts.join(", "))).size(10.5).color(Color32::BLACK))
                    .fill(pal.bad),
            );
            if b.on_hover_text("Output monitoring is active. Click to return to normal stereo.").clicked() {
                src.monitor.set_mode(ListenMode::Stereo);
                src.monitor.audition.store(false, Ordering::Relaxed);
                src.monitor.gain_enabled.store(false, Ordering::Relaxed);
            }
        }
        if self.analyzer.recorder.is_recording() {
            let secs = self.analyzer.recorder.recorded_frames as f32 / self.analyzer.sample_rate;
            let b = row.add(
                egui::Button::new(RichText::new(format!("REC {}", crate::util::fmt_duration(secs as f64))).size(10.5).color(Color32::WHITE))
                    .fill(pal.bad),
            );
            if b.on_hover_text("Click to stop recording").clicked() {
                self.stop_recording();
            }
        }
        if self.analyzer.idle {
            row.label(RichText::new("no audio").size(10.0).color(pal.dim))
                .on_hover_text("The host isn't sending audio (stopped, bypassed, or no input)");
        }

        row.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui.selectable_label(self.st.show_settings, "Settings").on_hover_text("Settings (S)").clicked() {
                self.st.show_settings = !self.st.show_settings;
            }
            self.presets_menu(ui, s);
            if ui.button("Reset").on_hover_text("Reset loudness, peaks and clip indicators (R)").clicked() {
                src.loudness.request_reset();
                src.clear_clips.store(true, Ordering::Relaxed);
                self.analyzer.levels.reset();
                self.analyzer.spectrum.reset_peaks();
                self.analyzer.spectrum.reset_average();
            }
            self.capture_buttons(ui, s, pal);
            if env.can_monitor {
                let mut mode = src.monitor.mode();
                let before = mode;
                egui::ComboBox::from_id_salt("mb-listen")
                    .width(78.0)
                    .selected_text(if mode == ListenMode::Stereo { "Listen".to_owned() } else { mode.label().to_owned() })
                    .show_ui(ui, |ui| {
                        for &m in ListenMode::ALL {
                            ui.selectable_value(&mut mode, m, m.label());
                        }
                    })
                    .response
                    .on_hover_text("Changes what you hear from this plugin (not saved)");
                if mode != before {
                    src.monitor.set_mode(mode);
                }
            }
            if ui.available_width() > 70.0 {
                ui.label(
                    RichText::new(format!("{:.1} kHz", self.analyzer.sample_rate / 1000.0)).size(10.5).color(pal.dim),
                )
                .on_hover_text(env.source_label.clone());
            }
            host.toolbar(ui);
        });
    }

    /// The wordmark at the left of the toolbar. Its mark doubles as a tiny live level meter.
    fn logo(&self, ui: &mut Ui, s: &VizSettings, env: &EnvInfo, pal: &Pal) -> egui::Response {
        use draw::{fade, shade, stroke};
        let custom = !s.general.instance_name.trim().is_empty();
        let style = pal.look.logo;
        if style == LogoStyle::Text || custom {
            let name = if custom { s.general.instance_name.clone() } else { env.plugin_name.to_uppercase() };
            let accent = if custom { s.general.instance_color } else { pal.primary };
            return ui.label(RichText::new(name).font(draw::font_display(pal, 13.0)).strong().color(accent));
        }
        let word = match style {
            LogoStyle::Gem => env.plugin_name.to_lowercase(),
            LogoStyle::Word => env.plugin_name.clone(),
            _ => env.plugin_name.to_uppercase(),
        };
        let (size, color) = match style {
            LogoStyle::Box => (14.0, shade(pal.primary, 0.25)),
            LogoStyle::Led => (15.5, pal.text),
            LogoStyle::Word => (16.0, pal.text),
            _ => (15.0, pal.text),
        };
        let galley = ui.painter().layout_no_wrap(word, draw::font_display(pal, size), color);
        let mark_w = match style {
            LogoStyle::Word => 0.0,
            LogoStyle::Led => 14.0,
            _ => 22.0,
        };
        let tail = match style {
            LogoStyle::Box => 11.0,
            LogoStyle::Word => 9.0,
            LogoStyle::Led => 36.0,
            _ => 0.0,
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(mark_w + galley.size().x + tail, 20.0), egui::Sense::hover());
        let p = ui.painter();
        let pk = self.analyzer.levels.peak_db;
        let motion = pal.look.motion;
        let lv = |i: usize| if motion { ((pk[i.min(1)] + 48.0) / 48.0).clamp(0.0, 1.0) } else { 0.75 };
        let cy = rect.center().y;
        let bars = |p: &egui::Painter, m: Rect, c: Color32| {
            let shape = [0.55, 1.0, 0.72];
            for (i, k) in shape.iter().enumerate() {
                let level = if i == 1 { lv(0).max(lv(1)) } else { lv(i / 2) };
                let h = (m.height() - 5.0) * k * (0.3 + 0.7 * level);
                let x = m.left() + 3.5 + i as f32 * 3.5;
                p.rect_filled(Rect::from_min_max(egui::pos2(x, m.bottom() - 2.5 - h), egui::pos2(x + 2.0, m.bottom() - 2.5)), 0.0, c);
            }
        };
        match style {
            LogoStyle::Box => {
                let m = Rect::from_center_size(egui::pos2(rect.left() + 8.0, cy), vec2(15.0, 15.0));
                p.rect_filled(m.expand(2.0), 2.0, fade(pal.primary, 0.12 * pal.glow));
                p.rect_stroke(m, 1.0, stroke(1.0, pal.primary), egui::StrokeKind::Inside);
                bars(p, m, shade(pal.primary, 0.3));
            }
            LogoStyle::Gem => {
                let m = Rect::from_center_size(egui::pos2(rect.left() + 8.0, cy), vec2(16.0, 16.0));
                p.rect_filled(m.expand(3.0), 7.0, fade(pal.primary, 0.25 * pal.glow));
                p.rect_filled(m, 5.0, pal.primary);
                draw::radial(p, m.right_bottom() - vec2(3.0, 3.0), vec2(11.0, 11.0), fade(pal.tertiary, 0.85), fade(pal.tertiary, 0.0));
                p.rect_stroke(m, 5.0, stroke(1.0, fade(pal.primary, 0.9)), egui::StrokeKind::Inside);
                bars(p, m, Color32::WHITE);
            }
            LogoStyle::Led => {
                let c = egui::pos2(rect.left() + 5.0, cy);
                let on = !self.analyzer.idle;
                let led = if on { pal.bad } else { draw::mix(pal.bad, Color32::BLACK, 0.6) };
                if on {
                    p.circle_filled(c, 7.0, fade(pal.bad, 0.18));
                }
                p.circle_filled(c, 3.6, led);
                p.circle_filled(c - vec2(1.0, 1.0), 1.2, Color32::from_white_alpha(if on { 150 } else { 40 }));
            }
            _ => {}
        }
        let gpos = egui::pos2(rect.left() + mark_w, cy - galley.size().y / 2.0);
        let gw = galley.size().x;
        let gh = galley.size().y;
        p.galley(gpos, galley, color);
        match style {
            LogoStyle::Box => {
                if !motion || (pal.time * 1.4).fract() < 0.55 {
                    p.rect_filled(Rect::from_min_size(egui::pos2(gpos.x + gw + 3.0, cy - 5.5), vec2(7.0, 11.0)), 0.0, fade(pal.primary, 0.85));
                }
            }
            LogoStyle::Word => {
                p.rect_filled(Rect::from_min_size(egui::pos2(gpos.x + gw + 2.0, gpos.y + gh * 0.62), vec2(5.0, 5.0)), 0.0, pal.secondary);
            }
            LogoStyle::Led => {
                p.text(egui::pos2(gpos.x + gw + 6.0, cy + 1.0), egui::Align2::LEFT_CENTER, "MK II", egui::FontId::proportional(10.0), pal.dim);
            }
            _ => {}
        }
        resp
    }

    /// Toolbar menu for switching between the look presets.
    fn style_menu(&mut self, ui: &mut Ui, s: &mut VizSettings) {
        let current = Skin::matching(&s.theme.look);
        egui::ComboBox::from_id_salt("mb-style")
            .width(112.0)
            .selected_text(current.map(|k| k.label()).unwrap_or("Custom style"))
            .show_ui(ui, |ui| {
                for &k in Skin::ALL {
                    if ui.selectable_label(current == Some(k), k.label()).clicked() {
                        s.apply_style(k, self.st.link_look);
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.st.link_look, "Switch colors too")
                    .on_hover_text("Styles bring their own theme colors. Turn off to keep your colors.");
                if ui.button("Customize...").clicked() {
                    self.st.show_settings = true;
                    self.st.settings_tab = SettingsTab::Theme;
                }
            })
            .response
            .on_hover_text("Style preset. Every part can be changed in Settings > Theme.");
    }    fn stop_recording(&mut self) {
        match self.analyzer.recorder.stop_recording() {
            Some(p) => self.st.toast(format!("Saved {}", p.display())),
            None => {
                let e = self.analyzer.recorder.last_error.clone().unwrap_or_default();
                self.st.toast(format!("Recording failed: {e}"));
            }
        }
    }

    fn capture_buttons(&mut self, ui: &mut Ui, s: &mut VizSettings, pal: &Pal) {
        let rec = &mut self.analyzer.recorder;
        let label = if rec.is_recording() { "Stop" } else { "Rec" };
        let b = ui.add(egui::Button::new(RichText::new(label).color(if rec.is_recording() { pal.bad } else { pal.text })));
        if b.on_hover_text("Record the analyzed audio to a WAV file").clicked() {
            if rec.is_recording() {
                self.stop_recording();
            } else {
                self.analyzer.recorder.start_recording();
                self.st.toast("Recording started");
            }
        }
        if !s.general.clip_buffer {
            return;
        }
        let avail = self.analyzer.recorder.clip_available_s();
        let secs = s.general.clip_seconds.min(avail.max(0.0));
        let resp = ui
            .add(egui::Button::new(format!("Clip {:.0}s", secs)).sense(egui::Sense::click_and_drag()))
            .on_hover_text(
                "Drag into your DAW or a folder to export the last seconds of audio.\nClick to save to the Graticule folder.",
            );
        if resp.drag_started() {
            let path = recorder::timestamped("Clip", "wav");
            match self.analyzer.recorder.save_clip(secs, path) {
                Ok(p) => {
                    if let Err(e) = dragout::drag_files(vec![p.clone()]) {
                        self.st.drag_error = Some(e.clone());
                        self.st.toast(format!("Saved {} ({e})", p.display()));
                    }
                }
                Err(e) => self.st.toast(e),
            }
        } else if resp.clicked() {
            let path = recorder::timestamped("Clip", "wav");
            match self.analyzer.recorder.save_clip(secs, path) {
                Ok(p) => {
                    self.st.toast(format!("Saved {}", p.display()));
                    dragout::reveal(&p);
                }
                Err(e) => self.st.toast(e),
            }
        }
    }

    fn presets_menu(&mut self, ui: &mut Ui, s: &mut VizSettings) {
        ui.menu_button("Presets", |ui| {
            ui.set_min_width(200.0);
            if self.st.presets.is_empty() {
                ui.label(RichText::new("No presets yet").weak());
            }
            let mut load = None;
            for p in &self.st.presets {
                if ui.selectable_label(*p == self.st.preset_name, p).clicked() {
                    load = Some(p.clone());
                }
            }
            if let Some(p) = load {
                match presets::load_preset(&p) {
                    Ok(new) => {
                        *s = new;
                        self.st.preset_name = p.clone();
                        self.st.toast(format!("Loaded \"{p}\""));
                    }
                    Err(e) => self.st.toast(e),
                }
                ui.close_menu();
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.st.preset_name).hint_text("Preset name").desired_width(120.0));
                if ui.button("Save").clicked() {
                    match presets::save_preset(&self.st.preset_name, s) {
                        Ok(()) => {
                            self.st.presets = presets::list_presets();
                            self.st.toast(format!("Saved \"{}\"", self.st.preset_name));
                        }
                        Err(e) => self.st.toast(e),
                    }
                }
            });
            if ui
                .button("Save as default for new instances")
                .on_hover_text("Saved as the preset named \"Default\"")
                .clicked()
            {
                match presets::save_preset("Default", s) {
                    Ok(()) => {
                        self.st.presets = presets::list_presets();
                        self.st.toast("New instances will start with these settings");
                    }
                    Err(e) => self.st.toast(e),
                }
                ui.close_menu();
            }
            if !self.st.preset_name.is_empty()
                && self.st.presets.contains(&self.st.preset_name)
                && ui.button(format!("Delete \"{}\"", self.st.preset_name)).clicked()
            {
                let _ = presets::delete_preset(&self.st.preset_name);
                self.st.presets = presets::list_presets();
                self.st.preset_name.clear();
                ui.close_menu();
            }
            ui.separator();
            if ui.button("Import...").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Graticule preset", &["json"]).pick_file() {
                    match presets::load_from(&path) {
                        Ok(new) => {
                            *s = new;
                            self.st.toast("Preset imported");
                        }
                        Err(e) => self.st.toast(e),
                    }
                }
                ui.close_menu();
            }
            if ui.button("Export...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Graticule preset", &["json"])
                    .set_file_name("Graticule preset.json")
                    .save_file()
                {
                    match presets::save_to(&path, s) {
                        Ok(()) => self.st.toast("Preset exported"),
                        Err(e) => self.st.toast(e),
                    }
                }
                ui.close_menu();
            }
            if ui.button("Open presets folder").clicked() {
                let dir = presets::presets_dir();
                let _ = std::fs::create_dir_all(&dir);
                dragout::reveal(&dir);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("Reset all settings").clicked() {
                let theme = s.theme.clone();
                *s = VizSettings::default();
                s.theme = theme;
                ui.close_menu();
            }
        });
    }

    fn overlays(&mut self, ui: &mut Ui, full: Rect, s: &VizSettings, src: &SourceShared, pal: &Pal) {
        let p = ui.painter();
        if let Some((msg, t)) = &self.st.status {
            let age = t.elapsed().as_secs_f32();
            if age < 3.5 {
                let a = (3.5 - age).min(1.0);
                let galley = p.layout_no_wrap(msg.clone(), egui::FontId::proportional(12.0), draw::with_alpha(pal.text, a));
                let size = galley.size() + vec2(18.0, 10.0);
                let r = Rect::from_center_size(egui::pos2(full.center().x, full.bottom() - 26.0), size);
                p.rect_filled(r, 6.0, draw::with_alpha(pal.panel, 0.95 * a));
                p.rect_stroke(r, 6.0, draw::stroke(1.0, draw::with_alpha(pal.primary, a)), egui::StrokeKind::Inside);
                p.galley(r.min + vec2(9.0, 5.0), galley, pal.text);
                ui.ctx().request_repaint();
            } else {
                self.st.status = None;
            }
        }
        if s.general.show_perf {
            let pf = &self.analyzer.perf;
            let text = format!(
                "{:.0} fps  frame {:.1} ms  analysis {:.2} ms\n{} frames/update  dropped {}  blocks {}\nsr {:.0} Hz  ch {}",
                pf.fps,
                pf.frame_ms,
                pf.analysis_ms,
                pf.frames_per_update,
                pf.dropped,
                src.blocks.load(Ordering::Relaxed),
                self.analyzer.sample_rate,
                self.analyzer.channels,
            );
            let galley = p.layout_no_wrap(text, egui::FontId::monospace(10.0), pal.text);
            let r = Rect::from_min_size(full.right_bottom() - galley.size() - vec2(16.0, 14.0), galley.size() + vec2(10.0, 6.0));
            p.rect_filled(r, 4.0, pal.tooltip_bg());
            p.galley(r.min + vec2(5.0, 3.0), galley, pal.text);
        }
    }
}

/// Widget styling (buttons, combo boxes, menus) to match the panel style.
fn skin_visuals(v: &mut egui::Visuals, pal: &Pal) {
    use draw::{fade, shade, stroke};
    let r = |x: u8| egui::CornerRadius::same(x);
    let set_radius = |v: &mut egui::Visuals, x: u8| {
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r(x);
            w.expansion = 0.0;
        }
        v.menu_corner_radius = r(x.saturating_add(2));
        v.window_corner_radius = r(x.saturating_add(2));
    };
    let w = &mut v.widgets;
    match pal.look.panel {
        PanelStyle::Flat => {}
        PanelStyle::Crt => {
            let g = pal.primary;
            w.inactive.weak_bg_fill = fade(g, 0.06);
            w.inactive.bg_fill = fade(g, 0.08);
            w.inactive.bg_stroke = stroke(1.0, fade(g, 0.35));
            w.inactive.fg_stroke = stroke(1.0, shade(g, 0.2));
            w.hovered.weak_bg_fill = fade(g, 0.16);
            w.hovered.bg_fill = fade(g, 0.18);
            w.hovered.bg_stroke = stroke(1.0, g);
            w.hovered.fg_stroke = stroke(1.0, shade(g, 0.5));
            w.active.weak_bg_fill = fade(g, 0.35);
            w.active.fg_stroke = stroke(1.0, Color32::WHITE);
            w.open.weak_bg_fill = fade(g, 0.16);
            v.window_stroke = stroke(1.0, fade(g, 0.4));
            v.selection.bg_fill = fade(g, 0.3);
            v.selection.stroke = stroke(1.0, g);
            set_radius(v, 1);
        }
        PanelStyle::Card => {
            w.inactive.weak_bg_fill = shade(pal.panel, 0.06);
            w.inactive.bg_fill = shade(pal.panel, 0.08);
            w.inactive.bg_stroke = stroke(1.0, pal.border);
            w.inactive.fg_stroke = stroke(1.0, pal.text);
            w.hovered.weak_bg_fill = draw::mix(pal.panel, pal.primary, 0.22);
            w.hovered.bg_fill = draw::mix(pal.panel, pal.primary, 0.25);
            w.hovered.bg_stroke = stroke(1.0, fade(pal.primary, 0.8));
            w.hovered.fg_stroke = stroke(1.0, Color32::WHITE);
            w.active.weak_bg_fill = pal.primary;
            w.active.fg_stroke = stroke(1.0, Color32::WHITE);
            w.open.weak_bg_fill = draw::mix(pal.panel, pal.primary, 0.18);
            v.window_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(140) };
            v.popup_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(120) };
            set_radius(v, 7);
        }
        PanelStyle::Bezel => {
            let metal = shade(pal.border, 0.12);
            w.inactive.weak_bg_fill = metal;
            w.inactive.bg_fill = shade(pal.border, 0.05);
            w.inactive.bg_stroke = stroke(1.0, Color32::from_black_alpha(170));
            w.inactive.fg_stroke = stroke(1.0, pal.text);
            w.hovered.weak_bg_fill = shade(pal.border, 0.24);
            w.hovered.bg_fill = shade(pal.border, 0.2);
            w.hovered.bg_stroke = stroke(1.0, fade(pal.primary, 0.8));
            w.hovered.fg_stroke = stroke(1.0, shade(pal.text, 0.3));
            w.active.weak_bg_fill = shade(pal.primary, -0.35);
            w.active.fg_stroke = stroke(1.0, shade(pal.text, 0.3));
            w.open.weak_bg_fill = shade(pal.border, 0.2);
            v.window_fill = shade(pal.border, -0.1);
            set_radius(v, 2);
        }
        PanelStyle::Paper => {
            w.inactive.weak_bg_fill = pal.panel;
            w.inactive.bg_fill = shade(pal.panel, -0.12);
            w.inactive.bg_stroke = stroke(1.0, pal.text);
            w.inactive.fg_stroke = stroke(1.0, pal.text);
            w.hovered.weak_bg_fill = pal.text;
            w.hovered.bg_fill = pal.text;
            w.hovered.bg_stroke = stroke(1.0, pal.text);
            w.hovered.fg_stroke = stroke(1.0, pal.panel);
            w.active.weak_bg_fill = pal.secondary;
            w.active.bg_stroke = stroke(1.0, pal.text);
            w.active.fg_stroke = stroke(1.0, pal.text);
            w.open.weak_bg_fill = shade(pal.panel, -0.06);
            w.open.fg_stroke = stroke(1.0, pal.text);
            v.selection.bg_fill = fade(pal.secondary, 0.35);
            v.selection.stroke = stroke(1.0, pal.text);
            v.window_stroke = stroke(1.0, pal.text);
            v.window_shadow = egui::epaint::Shadow { offset: [6, 6], blur: 0, spread: 0, color: fade(pal.text, 0.9) };
            v.popup_shadow = egui::epaint::Shadow { offset: [4, 4], blur: 0, spread: 0, color: fade(pal.text, 0.9) };
            set_radius(v, 0);
        }
    }
}
