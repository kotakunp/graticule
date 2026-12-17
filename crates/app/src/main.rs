//! Graticule standalone app: meters system audio, an input device, Audio Server streams from
//! the plugin, or a built-in test signal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod cli;
mod config;
mod platform;

use cli::Cli;
use config::{sanitize_profile, AppConfig};
use eframe::egui::{self, ViewportBuilder, WindowLevel};
use std::sync::Arc;

/// A small generated icon: three meter bars on a dark rounded square.
fn icon() -> egui::IconData {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    let bars = [(14.0, 0.55, [90, 200, 250]), (28.0, 0.85, [120, 230, 140]), (42.0, 0.7, [250, 190, 80])];
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let i = (y * N + x) * 4;
            let r = 12.0f32;
            let cx = fx.clamp(r, N as f32 - r);
            let cy = fy.clamp(r, N as f32 - r);
            let inside = (fx - cx).powi(2) + (fy - cy).powi(2) <= r * r;
            if !inside {
                continue;
            }
            let mut c = [22u8, 24, 30, 255];
            for (bx, h, col) in bars {
                let top = 54.0 - 44.0 * h;
                if fx >= bx && fx < bx + 9.0 && fy >= top && fy < 54.0 {
                    c = [col[0], col[1], col[2], 255];
                }
            }
            rgba[i..i + 4].copy_from_slice(&c);
        }
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::parse(args) {
        Ok(c) => c,
        Err(e) => {
            platform::attach_console();
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if cli.needs_console() {
        platform::attach_console();
        if cli.help {
            print!("{}", cli::HELP);
        } else if cli.version {
            println!("Graticule {}", env!("CARGO_PKG_VERSION"));
        } else if cli.list_devices {
            print!("{}", audio::list_devices());
        } else if cli.list_profiles {
            for p in config::list_profiles() {
                println!("{p}");
            }
        }
        return;
    }

    let profile = sanitize_profile(cli.profile.as_deref().unwrap_or("default"));
    let (mut cfg, load_error) = AppConfig::load(&profile);
    // Command-line options and --size/--fullscreen apply to this session only; keep the loaded
    // profile as the base so saving user edits does not bake temporary overrides into it.
    let base = cfg.clone();
    let mut notes: Vec<String> = load_error.into_iter().collect();
    notes.extend(app::apply_cli(&mut cfg, &cli));
    if cli.fullscreen {
        cfg.window.start_fullscreen = true;
    }

    if let Some(s) = cli.size {
        cfg.window.size = s;
    }
    let effective = cfg.clone();
    let w = &cfg.window;
    let title = if profile == "default" { "Graticule".to_owned() } else { format!("Graticule - {profile}") };
    let mut viewport = ViewportBuilder::default()
        .with_title(title)
        .with_app_id("graticule")
        .with_inner_size(w.size)
        .with_min_inner_size([260.0, 160.0])
        .with_transparent(true)
        .with_decorations(!w.borderless)
        .with_window_level(if w.always_on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal })
        .with_icon(Arc::new(icon()));
    if cli.background {
        viewport = viewport.with_active(false);
    }
    if let Some(p) = w.position {
        viewport = viewport.with_position(p);
    }
    if w.maximized {
        viewport = viewport.with_maximized(true);
    }
    if w.start_fullscreen || cli.fullscreen {
        viewport = viewport.with_fullscreen(true);
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, vsync: true, ..Default::default() };
    let start_fullscreen = w.start_fullscreen || cli.fullscreen;
    let snapshot = cli.snapshot.clone();
    let snapshot_delay = cli.snapshot_delay.unwrap_or(3.0);
    let open_settings = cli.settings;
    let settings_tab = cli.settings_tab;
    let background = cli.background;
    let result = eframe::run_native(
        "Graticule",
        options,
        Box::new(move |cc| {
            let mut app = app::GraticuleApp::new(cc, base, effective, profile, notes);
            if start_fullscreen {
                app.set_fullscreen_flag(true);
            }
            if let Some(path) = &snapshot {
                let delay = std::time::Duration::from_secs_f32(snapshot_delay.clamp(0.5, 600.0));
                app.snapshot_and_exit(path.into(), delay);
            }
            app.set_background(background);
            if open_settings {
                app.open_settings();
                if let Some(t) = settings_tab {
                    app.open_settings_tab(t);
                }
            }
            Ok(Box::new(app))
        }),
    );
    if let Err(e) = result {
        platform::attach_console();
        eprintln!("Graticule could not start: {e}");
        std::process::exit(1);
    }
}
