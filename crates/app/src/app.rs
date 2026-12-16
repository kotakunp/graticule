//! The standalone window: hosts the shared interface, the audio sources and window features.

use crate::audio::{Audio, DeviceLists};
use crate::config::{next_free_profile, AppConfig, SourceKind};
use crate::platform;
use eframe::egui::{
    self, vec2, Color32, CursorIcon, Key, ResizeDirection, RichText, Ui, ViewportBuilder, ViewportClass,
    ViewportCommand, ViewportId, WindowLevel,
};
use graticule_core::settings::{ModuleKind, VizSettings};
use graticule_core::testsignal::TestSignal;
use graticule_core::tools::{dragout, png, presets};
use graticule_core::ui::{EnvInfo, HostKind, HostRequest, HostUi, Viz};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Things the toolbar and settings tab ask the app to do after the frame.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Screenshot,
    ToggleFullscreen,
    NewWindow,
    Toast(String),
}

struct AppHost<'a> {
    audio: &'a mut Audio,
    cfg_source: &'a mut crate::config::SourceConfig,
    window: &'a mut crate::config::WindowConfig,
    devices: &'a mut DeviceLists,
    profile: &'a str,
    autostart: &'a mut Option<bool>,
    fullscreen: bool,
    actions: &'a mut Vec<Action>,
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        format!("{}...", s.chars().take(n.saturating_sub(3)).collect::<String>())
    }
}

impl AppHost<'_> {
    fn device_picker(&mut self, ui: &mut Ui, compact: bool) {
        let kind = self.cfg_source.kind;
        if !matches!(kind, SourceKind::System | SourceKind::Input) {
            return;
        }
        self.devices.refresh_if_stale();
        let (list, default, slot) = if kind == SourceKind::System {
            (&self.devices.outputs, &self.devices.default_output, &mut self.cfg_source.output_device)
        } else {
            (&self.devices.inputs, &self.devices.default_input, &mut self.cfg_source.input_device)
        };
        let default_label = format!("System default ({})", default.as_deref().unwrap_or("none"));
        if compact {
            ui.radio_value(slot, None, short(&default_label, 48));
            for name in list {
                ui.radio_value(slot, Some(name.clone()), short(name, 48));
            }
        } else {
            let selected = slot.clone().unwrap_or_else(|| default_label.clone());
            egui::ComboBox::from_id_salt("mb-app-device")
                .width(320.0)
                .selected_text(short(&selected, 52))
                .show_ui(ui, |ui| {
                    ui.selectable_value(slot, None, default_label.clone());
                    for name in list {
                        ui.selectable_value(slot, Some(name.clone()), name);
                    }
                });
        }
    }

    fn stream_picker(&mut self, ui: &mut Ui) {
        let streams = self.audio.streams();
        ui.radio_value(&mut self.cfg_source.server_stream, None, "Follow the newest stream");
        for s in &streams {
            let label = format!("{}  ({}, {:.1} kHz)", s.name, s.from.ip(), s.sample_rate / 1000.0);
            ui.radio_value(&mut self.cfg_source.server_stream, Some(s.name.clone()), label);
        }
        if let Some(name) = self.cfg_source.server_stream.clone() {
            if !streams.iter().any(|s| s.name == name) {
                ui.radio_value(&mut self.cfg_source.server_stream, Some(name.clone()), format!("{name} (offline)"));
            }
        }
        if streams.is_empty() {
            ui.label(
                RichText::new("No streams yet. Add \"Graticule Server\" to a track in your DAW and enable streaming.")
                    .weak()
                    .size(11.0),
            );
        }
    }

    fn source_kinds(&mut self, ui: &mut Ui) {
        for &k in SourceKind::available() {
            ui.radio_value(&mut self.cfg_source.kind, k, k.label());
        }
    }
}

impl HostUi for AppHost<'_> {
    fn toolbar(&mut self, ui: &mut Ui) {
        // The toolbar fills right to left; drop the extras when the window is narrow.
        let room = ui.available_width();
        if room > 210.0 {
            let pin = ui
                .add(egui::Button::new("Pin").selected(self.window.always_on_top))
                .on_hover_text("Keep this window above other windows (F10)");
            if pin.clicked() {
                self.window.always_on_top = !self.window.always_on_top;
            }
            if ui.button("Shot").on_hover_text("Save a screenshot and copy it to the clipboard (F12)").clicked() {
                self.actions.push(Action::Screenshot);
            }
        }
        if room < 50.0 {
            return;
        }
        let chars = ((ui.available_width() - 20.0) / 7.0).clamp(4.0, 22.0) as usize;
        let label = match self.cfg_source.kind {
            SourceKind::System | SourceKind::Input => self.audio.device().map(|d| short(d, chars)).unwrap_or_else(|| self.cfg_source.kind.label().to_owned()),
            SourceKind::Server => "Audio Server".to_owned(),
            SourceKind::Test => "Test signal".to_owned(),
        };
        let color = if self.audio.error.is_some() { Color32::from_rgb(230, 90, 80) } else { ui.visuals().text_color() };
        let r = ui.menu_button(RichText::new(label).size(11.5).color(color), |ui| {
            ui.set_min_width(260.0);
            ui.label(RichText::new("Source").strong());
            self.source_kinds(ui);
            ui.separator();
            match self.cfg_source.kind {
                SourceKind::System | SourceKind::Input => self.device_picker(ui, true),
                SourceKind::Server => self.stream_picker(ui),
                SourceKind::Test => {
                    for &t in TestSignal::ALL {
                        ui.radio_value(&mut self.cfg_source.test, t, t.label());
                    }
                }
            }
            if let Some(e) = &self.audio.error {
                ui.separator();
                ui.label(RichText::new(e).color(Color32::from_rgb(230, 90, 80)).size(11.0));
            }
        });
        let tip = match &self.audio.error {
            Some(e) => format!("{}\n{e}", self.audio.label),
            None => self.audio.label.clone(),
        };
        r.response.on_hover_text(tip);
    }

    fn settings_tab_name(&self) -> Option<&'static str> {
        Some("App")
    }

    fn settings_tab(&mut self, ui: &mut Ui, s: &mut VizSettings) {
        ui.vertical(|ui| self.settings_body(ui, s));
    }
}

impl AppHost<'_> {
    fn settings_body(&mut self, ui: &mut Ui, _s: &mut VizSettings) {
        let heading = |ui: &mut Ui, t: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(t).strong().size(13.5));
        };
        let note = |ui: &mut Ui, t: &str| {
            ui.label(RichText::new(t).weak().size(11.0));
        };

        heading(ui, "Audio source");
        ui.horizontal_wrapped(|ui| self.source_kinds(ui));
        match self.cfg_source.kind {
            SourceKind::System => {
                ui.horizontal(|ui| {
                    ui.label("Output device");
                    self.device_picker(ui, false);
                    if ui.button("Refresh").clicked() {
                        self.devices.refresh();
                    }
                });
                note(ui, "Meters everything this output device plays. \"System default\" follows Windows when you switch devices.");
            }
            SourceKind::Input => {
                ui.horizontal(|ui| {
                    ui.label("Input device");
                    self.device_picker(ui, false);
                    if ui.button("Refresh").clicked() {
                        self.devices.refresh();
                    }
                });
                if cfg!(target_os = "macos") {
                    note(ui, "To meter system audio on macOS, install a loopback driver (BlackHole, Loopback) and choose it here.");
                } else if cfg!(target_os = "linux") {
                    note(ui, "To meter system audio on Linux, choose the \"Monitor of ...\" device (PulseAudio / PipeWire).");
                }
            }
            SourceKind::Server => {
                ui.horizontal(|ui| {
                    ui.label("Port");
                    ui.add(egui::DragValue::new(&mut self.cfg_source.server_port).range(1024..=65535));
                    ui.checkbox(&mut self.cfg_source.server_lan, "Accept streams from the network");
                });
                ui.label("Stream");
                ui.indent("streams", |ui| self.stream_picker(ui));
                note(
                    ui,
                    "Insert the \"Graticule Server\" plugin on any track and enable streaming in its settings. \
                     For another computer, enable network streams here and enter this computer's IP in the plugin.",
                );
            }
            SourceKind::Test => {
                egui::ComboBox::from_id_salt("mb-app-test")
                    .width(240.0)
                    .selected_text(self.cfg_source.test.label())
                    .show_ui(ui, |ui| {
                        for &t in TestSignal::ALL {
                            ui.selectable_value(&mut self.cfg_source.test, t, t.label());
                        }
                    });
                note(ui, "Built-in signals for trying layouts and checking meter calibration.");
            }
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.audio.label).size(11.0));
            if ui.small_button("Restart").on_hover_text("Reopen the audio source").clicked() {
                self.audio.restart();
            }
        });
        if let Some(e) = &self.audio.error {
            ui.label(RichText::new(e).color(Color32::from_rgb(230, 90, 80)).size(11.0));
        }

        ui.separator();
        heading(ui, "Window");
        ui.checkbox(&mut self.window.always_on_top, "Always on top (F10)");
        ui.checkbox(&mut self.window.popouts_on_top, "Pop-out windows always on top");
        ui.checkbox(&mut self.window.borderless, "Borderless (F9). Alt+drag moves the window, edges resize it.");
        let mut fs = self.fullscreen;
        if ui.checkbox(&mut fs, "Fullscreen (F11)").changed() {
            self.actions.push(Action::ToggleFullscreen);
        }
        ui.checkbox(&mut self.window.start_fullscreen, "Start in fullscreen");
        egui::Grid::new("mb-app-window").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            if platform::supports_window_opacity() {
                ui.label("Window opacity");
                ui.add(egui::Slider::new(&mut self.window.opacity, 0.1..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                ui.end_row();
            }
            ui.label("Background opacity");
            ui.add(egui::Slider::new(&mut self.window.background_alpha, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)))
                .on_hover_text("Makes the background see-through while the meters stay solid");
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("Screenshot (F12)").clicked() {
                self.actions.push(Action::Screenshot);
            }
            if ui.button("Open screenshots folder").clicked() {
                let dir = platform::screenshots_dir();
                let _ = std::fs::create_dir_all(&dir);
                dragout::reveal(&dir);
            }
        });

        ui.separator();
        heading(ui, "Startup");
        let enabled = *self.autostart.get_or_insert_with(|| platform::autostart_enabled(self.profile));
        let mut on = enabled;
        if ui.checkbox(&mut on, "Launch at login").changed() {
            match platform::set_autostart(self.profile, on) {
                Ok(()) => *self.autostart = Some(on),
                Err(e) => self.actions.push(Action::Toast(format!("Could not change launch at login: {e}"))),
            }
        }
        ui.label(RichText::new(format!("Profile: {}", self.profile)).size(11.0));
        note(
            ui,
            "Each window has its own profile (layout, source and window settings). \
             Start a profile from the command line with --config <name>.",
        );
        ui.horizontal(|ui| {
            if ui.button("New window (Ctrl+N)").on_hover_text("Opens another Graticule window with a copy of these settings").clicked() {
                self.actions.push(Action::NewWindow);
            }
            if ui.button("Open config folder").clicked() {
                let dir = crate::config::profiles_dir();
                let _ = std::fs::create_dir_all(&dir);
                dragout::reveal(&dir);
            }
        });
    }
}

#[derive(Default)]
struct Applied {
    on_top: Option<bool>,
    opacity: Option<f32>,
    borderless: Option<bool>,
}

pub struct GraticuleApp {
    viz: Viz,
    cfg: AppConfig,
    saved: AppConfig,
    profile: String,
    audio: Audio,
    devices: DeviceLists,
    seen_generation: u64,
    applied: Applied,
    autostart: Option<bool>,
    fullscreen: bool,
    handle: Option<RawWindowHandle>,
    last_save: Instant,
    toasts: Vec<String>,
    frames: u64,
    snapshot: Option<Snapshot>,
    background: bool,
}

pub struct Snapshot {
    path: std::path::PathBuf,
    at: Instant,
    requested: bool,
    saved: bool,
}

fn write_png(path: &std::path::Path, image: &egui::ColorImage) {
    if let Err(e) = std::fs::write(path, png::encode_image(image)) {
        platform::attach_console();
        eprintln!("Could not write {}: {e}", path.display());
    }
}

fn screenshot_events(ctx: &egui::Context) -> Vec<Arc<egui::ColorImage>> {
    ctx.input(|i| {
        i.raw
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
            .collect()
    })
}

impl GraticuleApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cfg: AppConfig, profile: String, toasts: Vec<String>) -> Self {
        let handle = cc.window_handle().ok().map(|h| h.as_raw());
        Self {
            viz: Viz::new(),
            saved: cfg.clone(),
            cfg,
            profile,
            audio: Audio::new(),
            devices: DeviceLists::default(),
            seen_generation: u64::MAX,
            applied: Applied::default(),
            autostart: None,
            fullscreen: false,
            handle,
            last_save: Instant::now(),
            toasts,
            frames: 0,
            snapshot: None,
            background: false,
        }
    }

    /// Saves one PNG of the window after `delay` and closes the app (`--snapshot`).
    pub fn snapshot_and_exit(&mut self, path: std::path::PathBuf, delay: Duration) {
        self.snapshot = Some(Snapshot {
            path,
            at: Instant::now() + delay,
            requested: false,
            saved: false,
        });
    }

    /// Windows opened by the app don't take keyboard focus (`--background`).
    pub fn set_background(&mut self, on: bool) {
        self.background = on;
    }

    pub fn open_settings(&mut self) {
        self.viz.st.show_settings = true;
        self.viz.st.settings_tab = graticule_core::ui::SettingsTab::Host;
    }

    pub fn open_settings_tab(&mut self, tab: graticule_core::ui::SettingsTab) {
        self.viz.st.show_settings = true;
        self.viz.st.settings_tab = tab;
    }

    pub fn set_fullscreen_flag(&mut self, on: bool) {
        self.fullscreen = on;
    }

    fn save(&mut self) {
        match self.cfg.save(&self.profile) {
            Ok(()) => self.saved = self.cfg.clone(),
            Err(e) => self.viz.toast(format!("Could not save settings: {e}")),
        }
        self.last_save = Instant::now();
    }

    fn shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(Key::F12) {
                actions.push(Action::Screenshot);
            }
            if i.key_pressed(Key::F10) {
                self.cfg.window.always_on_top = !self.cfg.window.always_on_top;
            }
            if i.key_pressed(Key::F9) {
                self.cfg.window.borderless = !self.cfg.window.borderless;
            }
            if i.modifiers.command && i.key_pressed(Key::N) {
                actions.push(Action::NewWindow);
            }
        });
    }

    fn take_screenshots(&mut self, ctx: &egui::Context) {
        for image in screenshot_events(ctx) {
            if let Some(snap) = self.snapshot.as_mut().filter(|s| s.requested) {
                write_png(&snap.path, &image);
                snap.saved = true;
                continue;
            }
            let dir = platform::screenshots_dir();
            let name = format!("Graticule {}.png", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
            let path = dir.join(name);
            let result = std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(&path, png::encode_image(&image)))
                .map_err(|e| e.to_string());
            ctx.copy_image((*image).clone());
            match result {
                Ok(()) => self.viz.toast(format!("Screenshot saved to {} and copied", path.display())),
                Err(e) => self.viz.toast(format!("Screenshot copied, but saving failed: {e}")),
            }
        }
    }

    /// Alt+drag moves and the edges resize a borderless window.
    fn borderless_input(&self, ctx: &egui::Context) {
        if !self.cfg.window.borderless || self.fullscreen {
            return;
        }
        let (pos, pressed, alt, rect) =
            ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.modifiers.alt, i.screen_rect()));
        let Some(p) = pos else { return };
        const EDGE: f32 = 5.0;
        let (l, r) = (p.x - rect.left() < EDGE, rect.right() - p.x < EDGE);
        let (t, b) = (p.y - rect.top() < EDGE, rect.bottom() - p.y < EDGE);
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
            (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
            (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
            (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
            (true, ..) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
            (_, true, ..) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
            (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
            (.., true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
            _ => None,
        };
        if let Some((d, icon)) = dir {
            ctx.set_cursor_icon(icon);
            if pressed {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
            }
        } else if alt {
            ctx.set_cursor_icon(CursorIcon::Move);
            if pressed {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
    }

    fn apply_window_state(&mut self, ctx: &egui::Context) {
        let w = &self.cfg.window;
        if self.applied.on_top != Some(w.always_on_top) {
            let level = if w.always_on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
            self.applied.on_top = Some(w.always_on_top);
        }
        if self.applied.borderless != Some(w.borderless) {
            ctx.send_viewport_cmd(ViewportCommand::Decorations(!w.borderless));
            self.applied.borderless = Some(w.borderless);
        }
        let opacity = w.opacity.clamp(0.1, 1.0);
        if self.applied.opacity != Some(opacity) {
            if let Some(h) = self.handle {
                platform::set_window_opacity(h, opacity);
            }
            self.applied.opacity = Some(opacity);
        }
    }

    fn remember_geometry(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized, minimized, fullscreen) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized, v.minimized, v.fullscreen)
        });
        if let Some(f) = fullscreen {
            self.fullscreen = f;
        }
        if minimized == Some(true) || self.fullscreen {
            return;
        }
        if let Some(m) = maximized {
            self.cfg.window.maximized = m;
            if m {
                return;
            }
        }
        if let Some(o) = outer {
            // Windows parks minimized windows around -32000.
            if o.min.x > -16000.0 && o.min.y > -16000.0 {
                let p = [o.min.x.round(), o.min.y.round()];
                if self.cfg.window.position != Some(p) {
                    self.cfg.window.position = Some(p);
                }
            }
        }
        if let Some(r) = inner {
            let s = [r.width().round().max(200.0), r.height().round().max(120.0)];
            if self.cfg.window.size != s {
                self.cfg.window.size = s;
            }
        }
    }

    fn popouts(&mut self, ctx: &egui::Context, src: &Arc<graticule_core::tap::SourceShared>, env: &EnvInfo) {
        let modules = self.cfg.settings.layout.popped_out.clone();
        let on_top = self.cfg.window.popouts_on_top || self.cfg.window.always_on_top;
        let level = if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
        let mut closed: Vec<ModuleKind> = Vec::new();
        for m in modules {
            let id = popout_id(m);
            let builder = ViewportBuilder::default()
                .with_active(!self.background)
                .with_title(format!("{} - Graticule", m.label()))
                .with_inner_size([520.0, 340.0])
                .with_min_inner_size([180.0, 110.0])
                .with_window_level(level)
                .with_transparent(true);
            let viz = &mut self.viz;
            let s = &mut self.cfg.settings;
            ctx.show_viewport_immediate(id, builder, |ctx, class| {
                let pal = viz.pal(&s.theme);
                let mut draw = |ui: &mut Ui| {
                    let rect = ui.max_rect();
                    ui.painter().rect_filled(rect, 0.0, pal.bg);
                    let (inner, _) = ui.allocate_exact_size(rect.size(), egui::Sense::hover());
                    viz.module_ui(ui, inner.shrink(4.0), m, s, src, env, &pal);
                };
                if class == ViewportClass::Embedded {
                    let mut open = true;
                    egui::Window::new(m.label()).open(&mut open).default_size(vec2(420.0, 300.0)).show(ctx, |ui| draw(ui));
                    if !open {
                        closed.push(m);
                    }
                } else {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| draw(ui));
                    if ctx.input(|i| i.key_pressed(Key::Escape)) {
                        closed.push(m);
                    }
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    closed.push(m);
                }
            });
        }
        if !closed.is_empty() {
            self.cfg.settings.layout.popped_out.retain(|m| !closed.contains(m));
        }
    }

    fn new_window(&mut self) {
        let profile = next_free_profile();
        let mut copy = self.cfg.clone();
        copy.window.position = self.cfg.window.position.map(|p| [p[0] + 40.0, p[1] + 40.0]);
        let result = copy.save(&profile).and_then(|_| platform::spawn_window(&profile));
        match result {
            Ok(()) => self.viz.toast(format!("Opened window \"{profile}\"")),
            Err(e) => self.viz.toast(format!("Could not open a new window: {e}")),
        }
    }
}

fn popout_id(m: ModuleKind) -> ViewportId {
    ViewportId::from_hash_of(("graticule-popout", m as u8))
}

fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

impl eframe::App for GraticuleApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames += 1;
        self.audio.tick(&self.cfg.source);
        if self.audio.generation != self.seen_generation {
            self.seen_generation = self.audio.generation;
            self.viz.on_open(&self.audio.src);
            if let Some(e) = &self.audio.error {
                self.viz.toast(format!("Audio source unavailable: {e}"));
            }
        }
        for t in std::mem::take(&mut self.toasts) {
            self.viz.toast(t);
        }
        self.take_screenshots(ctx);

        let mut actions = Vec::new();
        self.shortcuts(ctx, &mut actions);

        let env = EnvInfo {
            host: HostKind::App,
            can_monitor: false,
            native_popouts: true,
            source_label: self.audio.label.clone(),
            plugin_name: "Graticule".to_owned(),
        };
        let src = self.audio.src.clone();

        // Background transparency is applied to a temporary copy of the theme colors so the
        // saved theme stays untouched.
        let alpha = self.cfg.window.background_alpha;
        let original = (self.cfg.settings.theme.background, self.cfg.settings.theme.panel);
        let tinted = (with_alpha(original.0, alpha), with_alpha(original.1, alpha.max(0.35)));
        let tint = alpha < 0.999;
        if tint {
            self.cfg.settings.theme.background = tinted.0;
            self.cfg.settings.theme.panel = tinted.1;
        }

        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let mut host = AppHost {
                audio: &mut self.audio,
                cfg_source: &mut self.cfg.source,
                window: &mut self.cfg.window,
                devices: &mut self.devices,
                profile: &self.profile,
                autostart: &mut self.autostart,
                fullscreen: self.fullscreen,
                actions: &mut actions,
            };
            self.viz.ui(ui, &mut self.cfg.settings, &src, &env, &mut host);
        });
        self.popouts(ctx, &src, &env);

        if tint {
            let t = &mut self.cfg.settings.theme;
            if t.background == tinted.0 {
                t.background = original.0;
            }
            if t.panel == tinted.1 {
                t.panel = original.1;
            }
        }

        for req in self.viz.take_host_requests() {
            actions.push(match req {
                HostRequest::ToggleFullscreen => Action::ToggleFullscreen,
                HostRequest::Screenshot => Action::Screenshot,
                HostRequest::ToggleAlwaysOnTop => {
                    self.cfg.window.always_on_top = !self.cfg.window.always_on_top;
                    continue;
                }
            });
        }
        if let Some(snap) = &mut self.snapshot {
            if !snap.requested && Instant::now() >= snap.at {
                snap.requested = true;
                actions.push(Action::Screenshot);
            }
            if snap.saved {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        for a in actions {
            match a {
                Action::Screenshot => ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default())),
                Action::ToggleFullscreen => {
                    self.fullscreen = !self.fullscreen;
                    ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
                }
                Action::NewWindow => self.new_window(),
                Action::Toast(t) => self.viz.toast(t),
            }
        }

        self.borderless_input(ctx);
        self.apply_window_state(ctx);
        if self.frames > 2 {
            self.remember_geometry(ctx);
        }
        if self.cfg != self.saved && self.last_save.elapsed() > Duration::from_secs(2) {
            self.save();
        }
        // Keeps the source watchdog and stream list current even when nothing is animating.
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.cfg != self.saved {
            let _ = self.cfg.save(&self.profile);
        }
    }
}

/// Applies the command line on top of the saved profile.
pub fn apply_cli(cfg: &mut AppConfig, cli: &crate::cli::Cli) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(name) = &cli.preset {
        match presets::load_preset(name) {
            Ok(s) => {
                cfg.settings = s;
                notes.push(format!("Loaded preset \"{name}\""));
            }
            Err(e) => notes.push(format!("Preset \"{name}\": {e}")),
        }
    }
    if let Some(k) = cli.source {
        cfg.source.kind = k;
    }
    if let Some(d) = &cli.device {
        if cfg.source.kind == SourceKind::Input {
            cfg.source.input_device = Some(d.clone());
        } else {
            cfg.source.output_device = Some(d.clone());
        }
    }
    if let Some(t) = cli.test {
        cfg.source.test = t;
        if cli.source.is_none() {
            cfg.source.kind = SourceKind::Test;
        }
    }
    if let Some(m) = cli.module {
        cfg.settings.layout.kind = graticule_core::settings::LayoutKind::Single;
        cfg.settings.layout.single = m;
    }
    if let Some(l) = cli.layout {
        cfg.settings.layout.kind = l;
    }
    if cli.showcase {
        let l = &mut cfg.settings.layout;
        l.kind = graticule_core::settings::LayoutKind::Grid;
        l.grid_cols = 5;
        l.grid_rows = 2;
        l.grid = ModuleKind::ALL.iter().copied().map(Some).collect();
    }
    if let Some(name) = &cli.theme {
        let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let want = norm(name);
        let mut all = graticule_core::theme::Theme::builtins();
        all.extend(presets::load_custom_themes());
        let found = all.iter().find(|t| norm(&t.name) == want).or_else(|| all.iter().find(|t| norm(&t.name).starts_with(&want)));
        match found {
            Some(t) => cfg.settings.apply_theme(t.clone()),
            None => notes.push(format!("Unknown theme \"{name}\"")),
        }
    }
    if let Some(k) = cli.style {
        cfg.settings.apply_style(k, false);
    }
    for &m in &cli.popouts {
        if !cfg.settings.layout.popped_out.contains(&m) {
            cfg.settings.layout.popped_out.push(m);
        }
    }
    if let Some(p) = cli.port {
        cfg.source.server_port = p;
    }
    if cli.lan {
        cfg.source.server_lan = true;
    }
    if let Some(t) = cli.on_top {
        cfg.window.always_on_top = t;
    }
    if cli.borderless {
        cfg.window.borderless = true;
    }
    if let Some(o) = cli.opacity {
        cfg.window.opacity = o;
    }
    if let Some(o) = cli.bg_opacity {
        cfg.window.background_alpha = o;
    }
    notes
}
