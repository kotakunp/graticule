use super::loudness::integrated_color;
use crate::tools::{dragout, recorder, report};
use crate::ui::draw::{self, stroke, with_alpha, Pal};
use crate::ui::ModuleCtx;
use crate::util::{fmt_db, fmt_duration};
use egui::{pos2, vec2, Align, Align2, Color32, Layout, Mesh, Pos2, Rect, Response, RichText, Shape, Ui, UiBuilder};
use std::sync::atomic::Ordering;

fn stat_grid(ui: &mut Ui, pal: &Pal, l: &crate::dsp::loudness::LoudnessSnapshot, target: f32, extra: &[(&str, String)]) {
    egui::Grid::new(ui.next_auto_id()).num_columns(4).spacing(vec2(14.0, 3.0)).show(ui, |ui| {
        let v = |ui: &mut Ui, label: &str, value: String, color: Color32| {
            ui.label(RichText::new(label).color(pal.dim).size(11.0));
            ui.label(RichText::new(value).monospace().color(color).size(12.5));
        };
        v(ui, "Integrated", format!("{} LUFS", fmt_db(l.integrated)), integrated_color(pal, l.integrated, target));
        v(ui, "Loudness range", format!("{:.1} LU", l.range.max(0.0)), pal.text);
        ui.end_row();
        v(ui, "Max short-term", format!("{} LUFS", fmt_db(l.short_term_max)), pal.text);
        v(ui, "Max momentary", format!("{} LUFS", fmt_db(l.momentary_max)), pal.text);
        ui.end_row();
        v(ui, "True peak", format!("{} dBTP", fmt_db(l.true_peak)), if l.true_peak > -1.0 { pal.bad } else { pal.text });
        v(ui, "Sample peak", format!("{} dBFS", fmt_db(l.sample_peak)), pal.text);
        ui.end_row();
        v(ui, "PLR", format!("{} LU", fmt_db(l.plr())), pal.text);
        v(ui, "Measured", fmt_duration(l.measured_s as f64), pal.text);
        ui.end_row();
        for pair in extra.chunks(2) {
            for (label, value) in pair {
                v(ui, label, value.clone(), pal.text);
            }
            ui.end_row();
        }
    });
}

fn histogram(ui: &mut Ui, pal: &Pal, dist: &[(f32, u32)], target: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.0), egui::Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 3.0, pal.well(0.3));
    let max = dist.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
    let (lo, hi) = (-50.0f32, 0.0f32);
    let xw = |db: f32| r.left() + ((db - lo) / (hi - lo)).clamp(0.0, 1.0) * r.width();
    let mut mesh = Mesh::default();
    for &(db, n) in dist {
        let x0 = xw(db);
        let x1 = xw(db + 1.0).max(x0 + 1.0);
        let h = n as f32 / max * (r.height() - 14.0);
        draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x0, r.bottom() - 12.0 - h), pos2(x1 - 0.5, r.bottom() - 12.0)), pal.primary);
    }
    p.add(mesh);
    let tx = xw(target);
    p.line_segment([pos2(tx, r.top()), pos2(tx, r.bottom() - 12.0)], stroke(1.0, pal.warn));
    for db in (-50..=0).step_by(10) {
        draw::small(&p, pos2(xw(db as f32), r.bottom() - 1.0), Align2::CENTER_BOTTOM, format!("{db}"), pal.dim);
    }
    draw::small(&p, r.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, "short-term loudness distribution (LUFS)", pal.dim);
}

fn log_chart(ui: &mut Ui, pal: &Pal, log: &[crate::dsp::loudness::LogEntry], target: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), egui::Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 3.0, pal.well(0.3));
    if log.len() < 2 {
        return;
    }
    let (lo, hi) = (-48.0f32, 0.0f32);
    let n = log.len();
    let step = (n / r.width().max(1.0) as usize).max(1);
    let pts: Vec<Pos2> = (0..n)
        .step_by(step)
        .filter(|&i| log[i].short_term.is_finite())
        .map(|i| pos2(r.left() + i as f32 / (n - 1) as f32 * r.width(), draw::db_to_y(log[i].short_term, lo, hi, r)))
        .collect();
    if pts.len() > 1 {
        p.add(draw::fill_under(&pts, r.bottom(), with_alpha(pal.primary, 0.25), with_alpha(pal.primary, 0.0)));
        p.add(Shape::line(pts, stroke(1.2, pal.primary)));
    }
    let ty = draw::db_to_y(target, lo, hi, r);
    draw::dashed(&p, &[pos2(r.left(), ty), pos2(r.right(), ty)], 1.0, pal.warn, 5.0);
    draw::small(&p, r.left_top() + vec2(4.0, 2.0), Align2::LEFT_TOP, "short-term loudness over the file", pal.dim);
}

pub fn draw_report(ui: &mut Ui, rect: Rect, _resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let p = ui.painter_at(rect);
    let file = mc.st.offline_report.is_some();
    draw::title(&p, rect, pal, if file { "LOUDNESS REPORT  ·  FILE" } else { "LOUDNESS REPORT  ·  LIVE" });
    let inner = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(6.0, 4.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
    let target = mc.s.loudness.target_lufs;
    egui::ScrollArea::vertical().id_salt("mb-report").auto_shrink([false, false]).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        let (snapshot, title) = match &mc.st.offline_report {
            Some(r) => (r.loudness, r.name.clone()),
            None => (mc.an.levels.loudness, "Live input".to_owned()),
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button("Analyze file...").on_hover_text("Measure an audio file offline (WAV, FLAC, MP3, OGG, AAC/M4A, AIFF)").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Audio", &["wav", "flac", "mp3", "ogg", "aif", "aiff", "m4a", "aac", "caf", "mkv"])
                    .pick_file()
                {
                    mc.st.offline = Some(crate::tools::offline::Job::start(path));
                }
            }
            if file && ui.button("Back to live").clicked() {
                mc.st.offline_report = None;
            }
            if !file && ui.button("Reset").on_hover_text("Restart the live measurement (R)").clicked() {
                mc.src.loudness.request_reset();
            }
            if ui.button("Copy").on_hover_text("Copy the report as text").clicked() {
                ui.ctx().copy_text(report::summary_text(&title, &snapshot, &mc.s.report.platforms));
                mc.st.toast("Report copied");
            }
            if ui.button("Save...").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Text", &["txt"]).set_file_name("Loudness report.txt").save_file() {
                    match std::fs::write(&path, report::summary_text(&title, &snapshot, &mc.s.report.platforms)) {
                        Ok(()) => mc.st.toast(format!("Saved {}", path.display())),
                        Err(e) => mc.st.toast(e.to_string()),
                    }
                }
            }
            if ui.button("Export CSV").on_hover_text("Loudness over time (10 values per second)").clicked() {
                let log = match &mc.st.offline_report {
                    Some(r) => r.log.clone(),
                    None => mc.src.loudness.log.latest(usize::MAX),
                };
                let path = recorder::timestamped("Loudness", "csv");
                match report::export_csv(&path, &log) {
                    Ok(()) => {
                        mc.st.toast(format!("Saved {}", path.display()));
                        dragout::reveal(&path);
                    }
                    Err(e) => mc.st.toast(e),
                }
            }
        });
        if let Some(job) = &mc.st.offline {
            ui.horizontal(|ui| {
                let f = job.progress.load(Ordering::Relaxed);
                ui.add(egui::ProgressBar::new(f).desired_width(ui.available_width() - 70.0).text(format!("Analyzing {:.0}%", f * 100.0)));
                if ui.button("Cancel").clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
        }
        ui.add_space(2.0);
        ui.label(RichText::new(&title).strong().color(pal.text));
        let extra: Vec<(&str, String)> = match &mc.st.offline_report {
            Some(r) => {
                vec![("Duration", fmt_duration(r.duration_s)), ("Format", format!("{:.1} kHz, {} ch", r.sample_rate / 1000.0, r.channels))]
            }
            None => Vec::new(),
        };
        stat_grid(ui, pal, &snapshot, target, &extra);
        ui.add_space(4.0);
        ui.separator();
        ui.label(RichText::new("Streaming and broadcast normalization").color(pal.dim).size(11.0));
        let results = report::platform_results(&snapshot, &mc.s.report.platforms);
        let mon = &mc.src.monitor;
        let previewing = mon.gain_enabled.load(Ordering::Relaxed);
        let preview_gain = mon.gain_db.load(Ordering::Relaxed);
        let can_preview = mc.env.can_monitor && !file;
        egui::Grid::new("mb-platforms").num_columns(if can_preview { 6 } else { 5 }).striped(true).spacing(vec2(12.0, 3.0)).show(
            ui,
            |ui| {
                for h in ["Platform", "Target", "Change", "Peak after", ""] {
                    ui.label(RichText::new(h).color(pal.dim).size(10.5));
                }
                if can_preview {
                    ui.label("");
                }
                ui.end_row();
                for (i, r) in results.iter().enumerate() {
                    ui.label(&r.name);
                    ui.label(RichText::new(format!("{:.0} LUFS", r.target)).monospace());
                    let gc = if r.gain < -0.05 {
                        pal.warn
                    } else if r.gain > 0.05 {
                        pal.good
                    } else {
                        pal.text
                    };
                    ui.label(RichText::new(format!("{:+.1} dB", r.gain)).monospace().color(gc));
                    ui.label(RichText::new(format!("{} dBTP", fmt_db(r.true_peak_after))).monospace().color(if r.over_limit {
                        pal.bad
                    } else {
                        pal.text
                    }));
                    if r.over_limit {
                        ui.label(RichText::new(format!("over {:.0} dBTP, may be limited", r.limit)).color(pal.bad).size(10.5));
                    } else if r.gain < -0.05 {
                        ui.label(RichText::new("turned down").color(pal.dim).size(10.5));
                    } else if r.gain > 0.05 {
                        ui.label(RichText::new("turned up").color(pal.dim).size(10.5));
                    } else {
                        ui.label("");
                    }
                    if can_preview {
                        let active = previewing && mc.s.report.preview_platform == i && (preview_gain - r.gain).abs() < 0.05;
                        if ui
                            .selectable_label(active, "Preview")
                            .on_hover_text("Hear your track at the level this platform would play it (applied to the plugin output)")
                            .clicked()
                        {
                            if active {
                                mon.gain_enabled.store(false, Ordering::Relaxed);
                            } else {
                                mc.s.report.preview_platform = i;
                                mon.gain_db.store(r.gain, Ordering::Relaxed);
                                mon.gain_enabled.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    ui.end_row();
                }
            },
        );
        if let Some(r) = &mc.st.offline_report {
            ui.add_space(4.0);
            log_chart(ui, pal, &r.log, target);
            histogram(ui, pal, &r.distribution, target);
        }
    });
}
