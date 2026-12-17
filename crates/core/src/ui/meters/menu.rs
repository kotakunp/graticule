use crate::settings::{MeterScale, RmsMode, Signal, VuChannel, VuKind};
use crate::tools::{dragout, recorder, report};
use crate::ui::ModuleCtx;
use egui::Ui;

pub fn loudness(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.loudness;
    ui.checkbox(&mut s.show_readout, "Numeric readout");
    ui.checkbox(&mut s.show_peak_bars, "Peak / RMS bars");
    ui.checkbox(&mut s.show_lufs_bars, "LUFS bars");
    ui.checkbox(&mut s.horizontal, "Horizontal bars");
    ui.menu_button("RMS", |ui| {
        for &m in RmsMode::ALL {
            ui.radio_value(&mut s.rms_mode, m, m.label());
        }
        if s.rms_mode == RmsMode::Custom {
            ui.add(egui::Slider::new(&mut s.rms_custom_ms, 10.0..=5000.0).logarithmic(true).text("ms"));
        }
        ui.checkbox(&mut s.rms_plus3, "+3 dB (sine reads as peak, AES-17)");
    });
    ui.menu_button("Scale", |ui| {
        for &m in MeterScale::ALL {
            ui.radio_value(&mut s.scale, m, m.label());
        }
        ui.separator();
        for v in [-36.0f32, -48.0, -60.0, -72.0, -96.0] {
            ui.radio_value(&mut s.meter_min_db, v, format!("Floor {v:.0} dB"));
        }
    });
    ui.menu_button("Target", |ui| {
        for (v, l) in [
            (-9.0f32, "-9 (club / loud)"),
            (-11.0, "-11"),
            (-14.0, "-14 (streaming)"),
            (-16.0, "-16 (Apple, podcast)"),
            (-23.0, "-23 (EBU R128)"),
            (-24.0, "-24 (ATSC A/85)"),
            (-27.0, "-27 (Netflix)"),
        ] {
            ui.radio_value(&mut s.target_lufs, v, format!("{l} LUFS"));
        }
        ui.add(egui::DragValue::new(&mut s.target_lufs).range(-40.0..=0.0).speed(0.1).suffix(" LUFS"));
    });
    ui.add(egui::Slider::new(&mut s.peak_hold_s, 0.0..=10.0).text("Peak hold s"));
    ui.checkbox(&mut s.show_crest, "Crest factor");
    ui.checkbox(&mut s.show_psr_plr, "PSR / PLR");
    ui.checkbox(&mut s.reset_on_play, "Reset when playback starts");
    ui.checkbox(&mut s.pause_when_stopped, "Pause when transport stops");
    if ui.button("Reset measurement  (R)").clicked() {
        mc.src.loudness.request_reset();
        mc.an.levels.reset();
        ui.close_menu();
    }
}

pub fn vu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.vu;
    ui.menu_button("Type", |ui| {
        for &k in VuKind::ALL {
            ui.radio_value(&mut s.kind, k, k.label());
        }
    });
    ui.menu_button("Channel", |ui| {
        for &c in VuChannel::ALL {
            ui.radio_value(&mut s.channel, c, c.label());
        }
    });
    ui.menu_button("Calibration", |ui| {
        for v in [-24.0f32, -20.0, -18.0, -16.0, -14.0, -12.0] {
            ui.radio_value(&mut s.calibration_dbfs, v, format!("0 VU = {v:.0} dBFS"));
        }
        ui.add(egui::DragValue::new(&mut s.calibration_dbfs).range(-40.0..=0.0).speed(0.1).suffix(" dBFS"));
    });
    ui.add(egui::Slider::new(&mut s.peak_dbfs, -24.0..=0.0).text("Peak LED dBFS"));
    ui.add(egui::Slider::new(&mut s.clip_dbfs, -6.0..=0.0).text("Clip dBFS"));
}

pub fn tuner(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.tuner;
    ui.menu_button("Signal", |ui| {
        for &sig in Signal::ALL {
            ui.radio_value(&mut s.signal, sig, sig.label());
        }
    });
    ui.horizontal(|ui| {
        ui.label("A4");
        ui.add(egui::DragValue::new(&mut s.a4_hz).range(400.0..=480.0).speed(0.1).suffix(" Hz"));
        if ui.small_button("440").clicked() {
            s.a4_hz = 440.0;
        }
        if ui.small_button("432").clicked() {
            s.a4_hz = 432.0;
        }
    });
    ui.checkbox(&mut s.show_history, "Pitch history");
}

pub fn history(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.history;
    ui.menu_button("Time span", |ui| {
        for (v, l) in [
            (30.0f32, "30 s"),
            (60.0, "1 min"),
            (300.0, "5 min"),
            (600.0, "10 min"),
            (1800.0, "30 min"),
            (3600.0, "1 hour"),
            (10_800.0, "3 hours"),
        ] {
            ui.radio_value(&mut s.span_s, v, l);
        }
    });
    ui.menu_button("Range", |ui| {
        for (lo, hi) in [(-36.0f32, 0.0f32), (-48.0, 0.0), (-54.0, 0.0), (-60.0, -10.0), (-40.0, -10.0)] {
            if ui.radio(s.min_db == lo && s.max_db == hi, format!("{lo:.0} .. {hi:.0} LUFS")).clicked() {
                s.min_db = lo;
                s.max_db = hi;
            }
        }
    });
    ui.checkbox(&mut s.show_momentary, "Momentary");
    ui.checkbox(&mut s.show_short_term, "Short-term");
    ui.checkbox(&mut s.show_integrated, "Integrated");
    if ui.button("Export CSV").clicked() {
        let path = recorder::timestamped("Loudness", "csv");
        match report::export_csv(&path, &mc.src.loudness.log.latest(usize::MAX)) {
            Ok(()) => {
                mc.st.toast(format!("Saved {}", path.display()));
                dragout::reveal(&path);
            }
            Err(e) => mc.st.toast(e),
        }
        ui.close_menu();
    }
    if ui.button("Reset  (R)").clicked() {
        mc.src.loudness.request_reset();
        ui.close_menu();
    }
}

pub fn report(ui: &mut Ui, mc: &mut ModuleCtx) {
    if ui.button("Analyze file...").clicked() {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Audio", &["wav", "flac", "mp3", "ogg", "aif", "aiff", "m4a", "aac", "caf", "mkv"])
            .pick_file()
        {
            mc.st.offline = Some(crate::tools::offline::Job::start(path));
        }
        ui.close_menu();
    }
    if mc.st.offline_report.is_some() && ui.button("Back to live").clicked() {
        mc.st.offline_report = None;
        ui.close_menu();
    }
    if ui.button("Edit platforms...").clicked() {
        mc.st.show_settings = true;
        mc.st.settings_tab = crate::ui::modules::descriptor(crate::settings::ModuleKind::Report).tab;
        ui.close_menu();
    }
}
