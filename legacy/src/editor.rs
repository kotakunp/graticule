use crate::analysis::{
    gain_to_db, gonio_points, sample_band, Analyzer, FREQ_MAX, FREQ_MIN, HISTORY_LEN, SPEC_COLS,
    WAVE_COLS,
};
use crate::settings::{ChannelMode, MainView, Signal, TopView, VizSettings};
use crate::{MeterboxParams, SharedState};
use nih_plug::prelude::Editor;
use nih_plug_egui::egui::{
    pos2, vec2, Align, Align2, Button, Color32, ComboBox, Context, FontId, Layout, Mesh, Painter,
    Pos2, Rect, RichText, ScrollArea, Sense, Shape, Slider, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, Visuals,
};
use nih_plug_egui::{create_egui_editor, resizable_window::ResizableWindow};
use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

const BG: Color32 = Color32::from_rgb(12, 13, 17);
const PANEL: Color32 = Color32::from_rgb(20, 22, 28);
const BORDER: Color32 = Color32::from_rgb(36, 39, 48);
const GRID: Color32 = Color32::from_rgb(30, 33, 41);
const GRID_STRONG: Color32 = Color32::from_rgb(46, 50, 62);
const TEXT: Color32 = Color32::from_rgb(214, 218, 227);
const TEXT_DIM: Color32 = Color32::from_rgb(118, 125, 140);
const ACCENT: Color32 = Color32::from_rgb(90, 200, 250);
const ACCENT2: Color32 = Color32::from_rgb(255, 159, 67);
const PURPLE: Color32 = Color32::from_rgb(175, 130, 255);
const GREEN: Color32 = Color32::from_rgb(76, 217, 100);
const YELLOW: Color32 = Color32::from_rgb(255, 204, 0);
const RED: Color32 = Color32::from_rgb(255, 69, 58);

const METER_MIN_DB: f32 = -60.0;
const METER_MAX_DB: f32 = 3.0;

pub struct EditorState {
    analyzer: Analyzer,
    shared: Arc<SharedState>,
    show_settings: bool,
    last_frame: Option<Instant>,
}

pub fn create(params: Arc<MeterboxParams>, shared: Arc<SharedState>) -> Option<Box<dyn Editor>> {
    let egui_state = params.editor_state.clone();
    let state = EditorState {
        analyzer: Analyzer::new(),
        shared,
        show_settings: false,
        last_frame: None,
    };

    create_egui_editor(
        params.editor_state.clone(),
        state,
        |ctx, state| {
            setup_style(ctx);
            state.last_frame = None;
            // Anything still queued was captured before the window opened.
            if let Ok(mut consumer) = state.shared.consumer.lock() {
                let n = consumer.slots();
                if let Ok(chunk) = consumer.read_chunk(n) {
                    chunk.commit_all();
                }
            }
        },
        move |ctx, _setter, state| {
            let now = Instant::now();
            let dt = state
                .last_frame
                .map(|t| (now - t).as_secs_f32())
                .unwrap_or(1.0 / 60.0)
                .clamp(0.001, 0.1);
            state.last_frame = Some(now);

            let mut settings = params
                .settings
                .read()
                .map(|s| s.clone())
                .unwrap_or_default();
            let before = settings.clone();

            state.analyzer.update(ctx, &state.shared, &settings, dt);

            ResizableWindow::new("meterbox-window")
                .min_size(Vec2::new(560.0, 320.0))
                .show(ctx, egui_state.as_ref(), |ui| {
                    draw_root(ui, state, &mut settings);
                });

            if settings != before {
                if let Ok(mut s) = params.settings.write() {
                    *s = settings;
                }
            }
        },
    )
}

fn setup_style(ctx: &Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(10, 11, 14);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(30, 33, 41);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(42, 46, 57);
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(6.0, 4.0);
        style.spacing.slider_width = 130.0;
    });
}

// ---------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------

fn split_top(r: Rect, h: f32, gap: f32) -> (Rect, Rect) {
    let h = h.min(r.height());
    let top = Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + h));
    let rest = Rect::from_min_max(pos2(r.min.x, (r.min.y + h + gap).min(r.max.y)), r.max);
    (top, rest)
}

fn split_right(r: Rect, w: f32, gap: f32) -> (Rect, Rect) {
    let w = w.min(r.width());
    let right = Rect::from_min_max(pos2(r.max.x - w, r.min.y), r.max);
    let rest = Rect::from_min_max(r.min, pos2((r.max.x - w - gap).max(r.min.x), r.max.y));
    (rest, right)
}

fn draw_root(ui: &mut Ui, st: &mut EditorState, s: &mut VizSettings) {
    let full = ui.max_rect().shrink(6.0);
    let (header, mut body) = split_top(full, 24.0, 6.0);
    draw_header(ui, header, st, s);

    if st.show_settings {
        let (rest, side) = split_right(body, 270.0, 6.0);
        draw_settings(ui, side, st, s);
        body = rest;
    }
    if s.show_levels {
        let (rest, levels) = split_right(body, 200.0, 6.0);
        draw_levels(ui, levels, st, s);
        body = rest;
    }

    let (top, bottom) = split_top(body, (body.height() * 0.38).max(70.0), 6.0);
    match s.top_view {
        TopView::Waveform => draw_waveform(ui, top, &st.analyzer, s),
        TopView::Oscilloscope => draw_scope(ui, top, &st.analyzer, s),
        TopView::LoudnessHistory => draw_loudness_history(ui, top, st, s),
    }

    let mut main = bottom;
    if s.show_stereo {
        let w = (bottom.height() - 44.0)
            .min(bottom.width() * 0.4)
            .max(110.0);
        let (rest, stereo) = split_right(main, w, 6.0);
        draw_stereo(ui, stereo, &st.analyzer);
        main = rest;
    }
    match s.main_view {
        MainView::Spectrum => draw_spectrum(ui, main, &st.analyzer, s),
        MainView::Spectrogram => draw_spectrogram(ui, main, &st.analyzer),
    }
}

fn draw_header(ui: &mut Ui, rect: Rect, st: &mut EditorState, s: &mut VizSettings) {
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.label(RichText::new("METERBOX").strong().size(14.0).color(ACCENT));
    row.add_space(10.0);
    for view in TopView::ALL {
        if row.selectable_label(s.top_view == view, view.label()).clicked() {
            s.top_view = view;
        }
    }
    row.separator();
    for view in MainView::ALL {
        if row.selectable_label(s.main_view == view, view.label()).clicked() {
            s.main_view = view;
        }
    }
    row.separator();
    row.toggle_value(&mut s.show_stereo, "Stereo");
    row.toggle_value(&mut s.show_levels, "Levels");

    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.toggle_value(&mut st.show_settings, "Settings");
        ui.label(
            RichText::new(format!("{:.1} kHz", st.analyzer.sample_rate / 1000.0))
                .size(11.0)
                .color(TEXT_DIM),
        );
    });
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers
// ---------------------------------------------------------------------------------------------

fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

fn panel(painter: &Painter, rect: Rect, title: &str) {
    painter.rect_filled(rect, 6.0, PANEL);
    painter.rect_stroke(rect, 6.0, stroke(1.0, BORDER), StrokeKind::Inside);
    if !title.is_empty() {
        painter.text(
            rect.left_top() + vec2(8.0, 5.0),
            Align2::LEFT_TOP,
            title,
            FontId::proportional(10.5),
            TEXT_DIM,
        );
    }
}

fn small_text(painter: &Painter, pos: Pos2, anchor: Align2, text: impl ToString, color: Color32) {
    painter.text(pos, anchor, text, FontId::proportional(10.0), color);
}

fn readout(painter: &Painter, anchor: Pos2, bounds: Rect, text: String) {
    let galley = painter.layout_no_wrap(text, FontId::monospace(11.0), TEXT);
    let size = galley.size() + vec2(10.0, 6.0);
    let mut min = anchor + vec2(12.0, -size.y - 8.0);
    if min.x + size.x > bounds.right() {
        min.x = anchor.x - 12.0 - size.x;
    }
    if min.y < bounds.top() {
        min.y = anchor.y + 12.0;
    }
    let r = Rect::from_min_size(min, size);
    painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(8, 9, 12, 235));
    painter.rect_stroke(r, 4.0, stroke(1.0, GRID_STRONG), StrokeKind::Inside);
    painter.galley(r.min + vec2(5.0, 3.0), galley, TEXT);
}

fn fmt_db(v: f32) -> String {
    if v.is_finite() && v > -120.0 {
        format!("{v:.1}")
    } else {
        "-inf".to_owned()
    }
}

fn fmt_freq(f: f32) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}k", k.round())
        } else {
            format!("{k:.1}k")
        }
    } else {
        format!("{}", f.round())
    }
}

fn note_name(f: f32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    if f <= 0.0 {
        return String::new();
    }
    let midi = 69.0 + 12.0 * (f / 440.0).log2();
    let n = midi.round() as i32;
    let cents = ((midi - n as f32) * 100.0).round() as i32;
    format!(
        "{}{} {:+}c",
        NAMES[n.rem_euclid(12) as usize],
        n.div_euclid(12) - 1,
        cents
    )
}

fn freq_to_x(f: f32, plot: Rect) -> f32 {
    plot.left() + plot.width() * (f / FREQ_MIN).ln() / (FREQ_MAX / FREQ_MIN).ln()
}

fn x_to_freq(x: f32, plot: Rect) -> f32 {
    FREQ_MIN * (FREQ_MAX / FREQ_MIN).powf((x - plot.left()) / plot.width())
}

fn freq_to_y(f: f32, plot: Rect) -> f32 {
    plot.bottom() - plot.height() * (f / FREQ_MIN).ln() / (FREQ_MAX / FREQ_MIN).ln()
}

fn y_to_freq(y: f32, plot: Rect) -> f32 {
    FREQ_MIN * (FREQ_MAX / FREQ_MIN).powf((plot.bottom() - y) / plot.height())
}

fn db_to_y(db: f32, min: f32, max: f32, plot: Rect) -> f32 {
    let t = ((db - min) / (max - min)).clamp(0.0, 1.0);
    plot.bottom() - t * plot.height()
}

fn draw_freq_grid_vertical(painter: &Painter, plot: Rect) {
    for decade in [10.0f32, 100.0, 1000.0, 10000.0] {
        for m in 1..10 {
            let f = decade * m as f32;
            if !(FREQ_MIN..=FREQ_MAX).contains(&f) {
                continue;
            }
            let x = freq_to_x(f, plot);
            let major = matches!(m, 1 | 2 | 5);
            painter.line_segment(
                [pos2(x, plot.top()), pos2(x, plot.bottom())],
                stroke(1.0, if major { GRID_STRONG } else { GRID }),
            );
            if major {
                small_text(
                    painter,
                    pos2(x, plot.bottom() + 3.0),
                    Align2::CENTER_TOP,
                    fmt_freq(f),
                    TEXT_DIM,
                );
            }
        }
    }
}

fn draw_db_grid(painter: &Painter, plot: Rect, min: f32, max: f32, step: f32) {
    let mut d = (min / step).ceil() * step;
    while d <= max + 0.01 {
        let y = db_to_y(d, min, max, plot);
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            stroke(1.0, GRID),
        );
        small_text(
            painter,
            pos2(plot.left() - 4.0, y),
            Align2::RIGHT_CENTER,
            format!("{d:.0}"),
            TEXT_DIM,
        );
        d += step;
    }
}

fn fill_under(points: &[Pos2], bottom: f32, top: Color32, bot: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (i, p) in points.iter().enumerate() {
        mesh.colored_vertex(*p, top);
        mesh.colored_vertex(pos2(p.x, bottom), bot);
        if i > 0 {
            let b = i as u32 * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    mesh
}

fn signal_color(signal: Signal, index: usize) -> Color32 {
    match (signal, index) {
        (Signal::Side, _) => PURPLE,
        (Signal::Right, _) => ACCENT2,
        _ => ACCENT,
    }
}

// ---------------------------------------------------------------------------------------------
// Spectrum
// ---------------------------------------------------------------------------------------------

fn curve_points(db: &[f32], bin_hz: f32, plot: Rect, min_db: f32, max_db: f32) -> Vec<Pos2> {
    let n = plot.width().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let x = plot.left() + i as f32;
            let v = sample_band(db, bin_hz, x_to_freq(x - 0.5, plot), x_to_freq(x + 0.5, plot));
            pos2(x, db_to_y(v, min_db, max_db, plot))
        })
        .collect()
}

fn draw_spectrum(ui: &mut Ui, rect: Rect, an: &Analyzer, s: &VizSettings) {
    let painter = ui.painter_at(rect);
    let spec = &an.spectrum;
    panel(
        &painter,
        rect,
        &format!(
            "SPECTRUM  ·  {}  ·  FFT {}  ·  {:.1} dB/oct",
            s.spectrum_channels.label(),
            spec.fft_size(),
            s.slope_db_per_oct
        ),
    );
    let plot = Rect::from_min_max(rect.min + vec2(34.0, 22.0), rect.max - vec2(10.0, 18.0));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let (min_db, max_db) = (s.spectrum_min_db, s.spectrum_max_db.max(s.spectrum_min_db + 6.0));
    draw_freq_grid_vertical(&painter, plot);
    let step = if max_db - min_db > 60.0 { 12.0 } else { 6.0 };
    draw_db_grid(&painter, plot, min_db, max_db, step);

    let bin_hz = an.sample_rate / spec.fft_size() as f32;
    let signals = spec.signals();
    let mut first_curve: Vec<Pos2> = Vec::new();
    for (ci, curve) in spec.curves.iter().enumerate() {
        let color = signal_color(signals.get(ci).copied().unwrap_or(Signal::Mid), ci);
        let points = curve_points(curve, bin_hz, plot, min_db, max_db);
        let fill_alpha = if spec.curves.len() > 1 { 0.18 } else { 0.32 };
        painter.add(Shape::mesh(fill_under(
            &points,
            plot.bottom(),
            color.gamma_multiply(fill_alpha),
            color.gamma_multiply(0.02),
        )));
        if s.spectrum_peak_hold {
            if let Some(peaks) = spec.peaks.get(ci) {
                let peak_points = curve_points(peaks, bin_hz, plot, min_db, max_db);
                painter.add(Shape::line(
                    peak_points,
                    stroke(1.0, color.gamma_multiply(0.4)),
                ));
            }
        }
        if ci == 0 {
            first_curve = points.clone();
        }
        painter.add(Shape::line(points, stroke(1.5, color)));
    }

    if signals.len() > 1 {
        for (i, sig) in signals.iter().enumerate() {
            small_text(
                &painter,
                pos2(rect.right() - 10.0 - 46.0 * (signals.len() - 1 - i) as f32, rect.top() + 6.0),
                Align2::RIGHT_TOP,
                sig.label(),
                signal_color(*sig, i),
            );
        }
    }

    let response = ui.interact(plot, ui.id().with("spectrum-hover"), Sense::hover());
    if let Some(pos) = response.hover_pos() {
        let f = x_to_freq(pos.x, plot);
        painter.line_segment(
            [pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())],
            stroke(1.0, TEXT_DIM.gamma_multiply(0.6)),
        );
        let level = spec
            .curves
            .first()
            .map(|c| sample_band(c, bin_hz, x_to_freq(pos.x - 0.5, plot), x_to_freq(pos.x + 0.5, plot)))
            .unwrap_or(-160.0);
        let idx = (pos.x - plot.left()).round().max(0.0) as usize;
        if let Some(p) = first_curve.get(idx) {
            painter.circle_filled(*p, 3.0, TEXT);
        }
        readout(
            &painter,
            pos,
            plot,
            format!("{} Hz  {}\n{} dB", fmt_freq(f), note_name(f), fmt_db(level)),
        );
    }
}

fn draw_spectrogram(ui: &mut Ui, rect: Rect, an: &Analyzer) {
    let painter = ui.painter_at(rect);
    panel(&painter, rect, "SPECTROGRAM");
    let plot = Rect::from_min_max(rect.min + vec2(34.0, 22.0), rect.max - vec2(10.0, 10.0));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }

    if let Some(texture) = &an.spectrogram.texture {
        // The texture is a ring buffer: draw the oldest part on the left, the newest on the right.
        let split = an.spectrogram.write_col as f32 / SPEC_COLS as f32;
        let x_split = plot.left() + plot.width() * (1.0 - split);
        painter.image(
            texture.id(),
            Rect::from_min_max(plot.min, pos2(x_split, plot.bottom())),
            Rect::from_min_max(pos2(split, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.image(
            texture.id(),
            Rect::from_min_max(pos2(x_split, plot.top()), plot.max),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(split, 1.0)),
            Color32::WHITE,
        );
    }

    for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        let y = freq_to_y(f, plot);
        painter.line_segment(
            [pos2(plot.left() - 3.0, y), pos2(plot.left(), y)],
            stroke(1.0, TEXT_DIM),
        );
        small_text(
            &painter,
            pos2(plot.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            fmt_freq(f),
            TEXT_DIM,
        );
    }

    let response = ui.interact(plot, ui.id().with("spectrogram-hover"), Sense::hover());
    if let Some(pos) = response.hover_pos() {
        let f = y_to_freq(pos.y, plot);
        painter.line_segment(
            [pos2(plot.left(), pos.y), pos2(plot.right(), pos.y)],
            stroke(1.0, Color32::from_white_alpha(70)),
        );
        readout(&painter, pos, plot, format!("{} Hz  {}", fmt_freq(f), note_name(f)));
    }
}

// ---------------------------------------------------------------------------------------------
// Waveform / oscilloscope / loudness history
// ---------------------------------------------------------------------------------------------

fn band_color(low: f32, mid: f32, high: f32) -> Color32 {
    let m = low.max(mid).max(high).max(1e-6);
    let c = |v: f32| (35.0 + 220.0 * (v / m).powf(0.9)) as u8;
    Color32::from_rgb(c(low), c(mid), c(high))
}

fn draw_waveform(ui: &mut Ui, rect: Rect, an: &Analyzer, s: &VizSettings) {
    let painter = ui.painter_at(rect);
    panel(
        &painter,
        rect,
        &format!("WAVEFORM  ·  {:.1} s", s.waveform_seconds),
    );
    let plot = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 8.0));
    if plot.width() < 10.0 || plot.height() < 10.0 {
        return;
    }
    let mid_y = plot.center().y;
    let half = plot.height() * 0.5;
    for level in [-0.5f32, 0.5] {
        let y = mid_y - level * half;
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            stroke(1.0, GRID),
        );
    }
    painter.line_segment(
        [pos2(plot.left(), mid_y), pos2(plot.right(), mid_y)],
        stroke(1.0, GRID_STRONG),
    );

    let wf = &an.waveform;
    let col_w = plot.width() / WAVE_COLS as f32;
    let mut mesh = Mesh::default();
    for i in 0..WAVE_COLS {
        let c = wf.cols[(wf.write + i) % WAVE_COLS];
        let x0 = plot.left() + i as f32 * col_w;
        let x1 = x0 + col_w.max(1.0);
        let top = mid_y - c.max.clamp(-1.0, 1.0) * half;
        let mut bot = mid_y - c.min.clamp(-1.0, 1.0) * half;
        if bot - top < 1.0 {
            bot = top + 1.0;
        }
        let color = if s.waveform_band_colors {
            band_color(c.low, c.mid, c.high)
        } else {
            ACCENT
        };
        mesh.add_colored_rect(Rect::from_min_max(pos2(x0, top), pos2(x1, bot)), color);
    }
    painter.add(Shape::mesh(mesh));

    if s.waveform_band_colors {
        for (i, (label, color)) in [("LOW", RED), ("MID", GREEN), ("HIGH", Color32::from_rgb(90, 140, 255))]
            .into_iter()
            .enumerate()
        {
            small_text(
                &painter,
                pos2(rect.right() - 10.0 - 34.0 * (2 - i) as f32, rect.top() + 6.0),
                Align2::RIGHT_TOP,
                label,
                color,
            );
        }
    }
}

fn draw_scope(ui: &mut Ui, rect: Rect, an: &Analyzer, s: &VizSettings) {
    let painter = ui.painter_at(rect);
    panel(
        &painter,
        rect,
        &format!(
            "OSCILLOSCOPE  ·  {:.0} ms{}",
            s.scope_ms,
            if s.scope_trigger { "  ·  trigger" } else { "" }
        ),
    );
    let plot = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 8.0));
    if plot.width() < 10.0 || plot.height() < 10.0 {
        return;
    }
    let mid_y = plot.center().y;
    let half = plot.height() * 0.5;
    for i in 1..10 {
        let x = plot.left() + plot.width() * i as f32 / 10.0;
        painter.line_segment(
            [pos2(x, plot.top()), pos2(x, plot.bottom())],
            stroke(1.0, GRID),
        );
    }
    for level in [-0.5f32, 0.5] {
        let y = mid_y - level * half;
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            stroke(1.0, GRID),
        );
    }
    painter.line_segment(
        [pos2(plot.left(), mid_y), pos2(plot.right(), mid_y)],
        stroke(1.0, GRID_STRONG),
    );

    let sr = an.sample_rate;
    let n = ((s.scope_ms / 1000.0 * sr) as usize).clamp(16, HISTORY_LEN / 4);
    let search = if s.scope_trigger { (sr / 20.0) as usize } else { 0 };
    let total = n + search;
    let samples: Vec<f32> = an
        .history
        .iter_range(total, 0)
        .map(|f| Signal::Mid.sample(f))
        .collect();
    let mut start = total - n;
    if s.scope_trigger {
        for t in (1..=total - n).rev() {
            if samples[t - 1] < 0.0 && samples[t] >= 0.0 {
                start = t;
                break;
            }
        }
    }
    let seg = &samples[start..start + n];
    let y_of = |v: f32| mid_y - v.clamp(-1.0, 1.0) * half;

    let max_points = (plot.width() * 2.0) as usize;
    let points: Vec<Pos2> = if n <= max_points {
        seg.iter()
            .enumerate()
            .map(|(i, &v)| pos2(plot.left() + plot.width() * i as f32 / (n - 1) as f32, y_of(v)))
            .collect()
    } else {
        let cols = plot.width() as usize;
        let mut pts = Vec::with_capacity(cols * 2);
        for c in 0..cols {
            let a = c * n / cols;
            let b = ((c + 1) * n / cols).max(a + 1).min(n);
            let (lo, hi) = seg[a..b]
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            let x = plot.left() + c as f32;
            pts.push(pos2(x, y_of(hi)));
            pts.push(pos2(x, y_of(lo)));
        }
        pts
    };
    painter.add(Shape::line(points, stroke(1.5, ACCENT)));
}

fn draw_loudness_history(ui: &mut Ui, rect: Rect, st: &EditorState, s: &VizSettings) {
    let painter = ui.painter_at(rect);
    panel(
        &painter,
        rect,
        &format!("LOUDNESS HISTORY  ·  {:.0} s", s.loudness_history_s),
    );
    let plot = Rect::from_min_max(rect.min + vec2(34.0, 22.0), rect.max - vec2(10.0, 10.0));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let (min, max) = (-54.0, 0.0);
    draw_db_grid(&painter, plot, min, max, 6.0);

    let target_y = db_to_y(s.lufs_target, min, max, plot);
    painter.line_segment(
        [pos2(plot.left(), target_y), pos2(plot.right(), target_y)],
        stroke(1.0, YELLOW.gamma_multiply(0.5)),
    );
    let integrated = st.shared.loudness.integrated.load(Ordering::Relaxed);
    if integrated.is_finite() {
        let y = db_to_y(integrated, min, max, plot);
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            stroke(1.0, GREEN.gamma_multiply(0.8)),
        );
    }

    let lh = &st.analyzer.loudness_history;
    let count = (s.loudness_history_s * 10.0).max(2.0) as usize;
    let to_points = |values: &std::collections::VecDeque<f32>| -> Vec<Pos2> {
        let len = values.len();
        let skip = len.saturating_sub(count);
        values
            .iter()
            .enumerate()
            .skip(skip)
            .map(|(i, &v)| {
                let age = (len - 1 - i) as f32;
                let x = plot.right() - plot.width() * age / (count - 1) as f32;
                let v = if v.is_finite() { v } else { min };
                pos2(x, db_to_y(v, min, max, plot))
            })
            .collect()
    };
    let m_points = to_points(&lh.momentary);
    let s_points = to_points(&lh.short_term);
    if s_points.len() > 1 {
        painter.add(Shape::mesh(fill_under(
            &s_points,
            plot.bottom(),
            ACCENT2.gamma_multiply(0.18),
            ACCENT2.gamma_multiply(0.02),
        )));
    }
    painter.add(Shape::line(m_points, stroke(1.0, ACCENT.gamma_multiply(0.8))));
    painter.add(Shape::line(s_points, stroke(2.0, ACCENT2)));

    for (i, (label, color)) in [
        ("Momentary", ACCENT),
        ("Short-term", ACCENT2),
        ("Integrated", GREEN),
        ("Target", YELLOW),
    ]
    .into_iter()
    .enumerate()
    {
        small_text(
            &painter,
            pos2(rect.right() - 10.0 - 70.0 * (3 - i) as f32, rect.top() + 6.0),
            Align2::RIGHT_TOP,
            label,
            color,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Stereo
// ---------------------------------------------------------------------------------------------

fn draw_center_bar(
    painter: &Painter,
    rect: Rect,
    value: f32,
    color: Color32,
    labels: [&str; 3],
    caption: &str,
) {
    painter.rect_filled(rect, 3.0, Color32::from_rgb(12, 13, 17));
    let cx = rect.center().x;
    let x = cx + value.clamp(-1.0, 1.0) * rect.width() * 0.5;
    let bar = Rect::from_min_max(pos2(cx.min(x), rect.top() + 2.0), pos2(cx.max(x), rect.bottom() - 2.0));
    painter.rect_filled(bar, 2.0, color);
    painter.line_segment(
        [pos2(cx, rect.top()), pos2(cx, rect.bottom())],
        stroke(1.0, GRID_STRONG),
    );
    painter.rect_filled(
        Rect::from_center_size(pos2(x, rect.center().y), vec2(2.0, rect.height())),
        0.0,
        TEXT,
    );
    let y = rect.bottom() + 2.0;
    small_text(painter, pos2(rect.left(), y), Align2::LEFT_TOP, labels[0], TEXT_DIM);
    small_text(painter, pos2(cx, y), Align2::CENTER_TOP, labels[1], TEXT_DIM);
    small_text(painter, pos2(rect.right(), y), Align2::RIGHT_TOP, labels[2], TEXT_DIM);
    small_text(
        painter,
        pos2(rect.left(), rect.top() - 2.0),
        Align2::LEFT_BOTTOM,
        caption,
        TEXT_DIM,
    );
}

fn draw_stereo(ui: &mut Ui, rect: Rect, an: &Analyzer) {
    let painter = ui.painter_at(rect);
    panel(&painter, rect, "STEREO");
    let area = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 62.0));
    if area.width() < 20.0 || area.height() < 20.0 {
        return;
    }
    let side = area.width().min(area.height());
    let square = Rect::from_center_size(area.center(), Vec2::splat(side));
    let c = square.center();
    let radius = side * 0.5;

    // Guide lines: mid (vertical), side (horizontal), and the L / R axes.
    let d = radius * FRAC_1_SQRT_2;
    painter.line_segment([pos2(c.x, c.y - radius), pos2(c.x, c.y + radius)], stroke(1.0, GRID_STRONG));
    painter.line_segment([pos2(c.x - radius, c.y), pos2(c.x + radius, c.y)], stroke(1.0, GRID));
    painter.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], stroke(1.0, GRID));
    painter.line_segment([pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], stroke(1.0, GRID));
    painter.circle_stroke(c, radius, stroke(1.0, GRID));
    small_text(&painter, pos2(c.x - d - 2.0, c.y - d - 2.0), Align2::RIGHT_BOTTOM, "L", TEXT_DIM);
    small_text(&painter, pos2(c.x + d + 2.0, c.y - d - 2.0), Align2::LEFT_BOTTOM, "R", TEXT_DIM);
    small_text(&painter, pos2(c.x + 3.0, c.y - radius), Align2::LEFT_TOP, "M", TEXT_DIM);
    small_text(&painter, pos2(c.x + radius, c.y - 3.0), Align2::RIGHT_BOTTOM, "S", TEXT_DIM);

    let n = gonio_points(an.sample_rate);
    let gain = an.stereo.gonio_gain;
    let mut mesh = Mesh::default();
    for (i, f) in an.history.iter_range(n, 0).enumerate() {
        let m = (f[0] + f[1]) * FRAC_1_SQRT_2;
        let sd = (f[1] - f[0]) * FRAC_1_SQRT_2;
        let p = pos2(
            (c.x + sd * gain * radius).clamp(square.left(), square.right()),
            (c.y - m * gain * radius).clamp(square.top(), square.bottom()),
        );
        let age = i as f32 / n as f32;
        let alpha = (25.0 + 200.0 * age * age) as u8;
        mesh.add_colored_rect(
            Rect::from_center_size(p, Vec2::splat(1.6)),
            Color32::from_rgba_unmultiplied(120, 215, 255, alpha),
        );
    }
    painter.add(Shape::mesh(mesh));
    if gain > 1.05 {
        small_text(
            &painter,
            pos2(rect.right() - 8.0, rect.top() + 6.0),
            Align2::RIGHT_TOP,
            format!("+{:.0} dB", gain_to_db(gain)),
            TEXT_DIM,
        );
    }

    let corr = an.stereo.correlation;
    let corr_color = if corr < 0.0 {
        RED
    } else if corr < 0.3 {
        YELLOW
    } else {
        GREEN
    };
    let bar_w = rect.width() - 16.0;
    draw_center_bar(
        &painter,
        Rect::from_min_size(pos2(rect.left() + 8.0, rect.bottom() - 54.0), vec2(bar_w, 9.0)),
        corr,
        corr_color,
        ["-1", "0", "+1"],
        &format!("Correlation {corr:+.2}"),
    );
    let bal = an.stereo.balance;
    draw_center_bar(
        &painter,
        Rect::from_min_size(pos2(rect.left() + 8.0, rect.bottom() - 22.0), vec2(bar_w, 9.0)),
        bal,
        ACCENT,
        ["L", "C", "R"],
        &format!("Balance {:+.0}%", bal * 100.0),
    );
}

// ---------------------------------------------------------------------------------------------
// Levels / loudness
// ---------------------------------------------------------------------------------------------

fn meter_y(db: f32, rect: Rect) -> f32 {
    db_to_y(db, METER_MIN_DB, METER_MAX_DB, rect)
}

/// Draws a vertical bar up to `db`, colored by zones of `(upper_db, color)`.
fn draw_zoned_bar(painter: &Painter, rect: Rect, db: f32, zones: &[(f32, Color32)], alpha: f32) {
    let mut lo = METER_MIN_DB;
    for &(hi, color) in zones {
        if db <= lo {
            break;
        }
        let top = db.min(hi);
        let r = Rect::from_min_max(
            pos2(rect.left(), meter_y(top, rect)),
            pos2(rect.right(), meter_y(lo, rect)),
        );
        painter.rect_filled(r, 0.0, color.gamma_multiply(alpha));
        lo = hi;
    }
}

fn draw_levels(ui: &mut Ui, rect: Rect, st: &mut EditorState, s: &VizSettings) {
    let painter = ui.painter_at(rect);
    panel(&painter, rect, "LOUDNESS & LEVELS");
    let loud = &st.shared.loudness;
    let load = |a: &atomic_float::AtomicF32| a.load(Ordering::Relaxed);
    let integrated = load(&loud.integrated);
    let short_term = load(&loud.short_term);
    let momentary = load(&loud.momentary);
    let momentary_max = load(&loud.momentary_max);
    let range = load(&loud.range);
    let true_peak = load(&loud.true_peak[0]).max(load(&loud.true_peak[1]));

    let x0 = rect.left() + 10.0;
    let x1 = rect.right() - 10.0;
    let mut y = rect.top() + 22.0;

    let target_diff = (integrated - s.lufs_target).abs();
    let i_color = if !integrated.is_finite() {
        TEXT_DIM
    } else if target_diff <= 1.0 {
        GREEN
    } else if target_diff <= 3.0 {
        YELLOW
    } else {
        TEXT
    };
    small_text(&painter, pos2(x0, y), Align2::LEFT_TOP, "INTEGRATED", TEXT_DIM);
    small_text(
        &painter,
        pos2(x1, y),
        Align2::RIGHT_TOP,
        format!("target {:.0}", s.lufs_target),
        TEXT_DIM,
    );
    y += 13.0;
    painter.text(
        pos2(x0, y),
        Align2::LEFT_TOP,
        fmt_db(integrated),
        FontId::monospace(24.0),
        i_color,
    );
    painter.text(
        pos2(x1, y + 22.0),
        Align2::RIGHT_BOTTOM,
        "LUFS",
        FontId::proportional(11.0),
        TEXT_DIM,
    );
    y += 32.0;

    let rows: [(&str, String, &str, Color32); 5] = [
        ("Short-term", fmt_db(short_term), "LUFS", ACCENT2),
        ("Momentary", fmt_db(momentary), "LUFS", ACCENT),
        ("Max momentary", fmt_db(momentary_max), "LUFS", TEXT),
        ("Range", format!("{range:.1}"), "LU", TEXT),
        (
            "True peak",
            fmt_db(true_peak),
            "dBTP",
            if true_peak > -1.0 { RED } else { TEXT },
        ),
    ];
    for (label, value, unit, color) in rows {
        small_text(&painter, pos2(x0, y), Align2::LEFT_TOP, label, TEXT_DIM);
        painter.text(
            pos2(x1 - 30.0, y - 1.0),
            Align2::RIGHT_TOP,
            value,
            FontId::monospace(12.0),
            color,
        );
        small_text(&painter, pos2(x1, y), Align2::RIGHT_TOP, unit, TEXT_DIM);
        y += 16.0;
    }

    let button_rect = Rect::from_min_size(pos2(x0, y + 2.0), vec2(x1 - x0, 18.0));
    if ui
        .put(button_rect, Button::new(RichText::new("Reset").size(11.0)))
        .clicked()
    {
        loud.reset.store(true, Ordering::Release);
        st.analyzer.levels.reset();
        st.analyzer.loudness_history.clear();
    }
    y += 30.0;

    // Bars: L, R (RMS solid, peak translucent, hold line), then momentary and short-term LUFS.
    let bars = Rect::from_min_max(pos2(x0 + 22.0, y + 8.0), pos2(x1, rect.bottom() - 30.0));
    if bars.height() < 40.0 {
        return;
    }
    for d in [0.0f32, -6.0, -12.0, -18.0, -24.0, -36.0, -48.0, -60.0] {
        let yy = meter_y(d, bars);
        painter.line_segment(
            [pos2(bars.left() - 3.0, yy), pos2(bars.right(), yy)],
            stroke(1.0, GRID),
        );
        small_text(
            &painter,
            pos2(bars.left() - 5.0, yy),
            Align2::RIGHT_CENTER,
            format!("{d:.0}"),
            TEXT_DIM,
        );
    }

    let gap = 5.0;
    let group_gap = 10.0;
    let bar_w = (bars.width() - 2.0 * gap - group_gap) / 4.0;
    let mut x = bars.left();
    let mut bar_rects = [Rect::NOTHING; 4];
    for (i, r) in bar_rects.iter_mut().enumerate() {
        *r = Rect::from_min_max(pos2(x, bars.top()), pos2(x + bar_w, bars.bottom()));
        x += bar_w + if i == 1 { group_gap } else { gap };
    }

    let peak_zones = [(-12.0, GREEN), (-3.0, YELLOW), (METER_MAX_DB, RED)];
    let lufs_zones = [
        (s.lufs_target - 6.0, ACCENT.gamma_multiply(0.6)),
        (s.lufs_target + 1.0, ACCENT),
        (METER_MAX_DB, ACCENT2),
    ];
    let levels = &st.analyzer.levels;
    for ch in 0..2 {
        let r = bar_rects[ch];
        painter.rect_filled(r, 2.0, Color32::from_rgb(12, 13, 17));
        draw_zoned_bar(&painter, r, levels.peak_db[ch], &peak_zones, 0.35);
        draw_zoned_bar(&painter, r, levels.rms_db[ch], &peak_zones, 0.95);
        if levels.hold_db[ch] > METER_MIN_DB {
            let hy = meter_y(levels.hold_db[ch], r);
            painter.line_segment([pos2(r.left(), hy), pos2(r.right(), hy)], stroke(1.5, TEXT));
        }
        let clip = Rect::from_min_size(pos2(r.left(), r.top() - 7.0), vec2(r.width(), 4.0));
        painter.rect_filled(
            clip,
            1.0,
            if levels.clipped[ch] { RED } else { Color32::from_rgb(40, 22, 22) },
        );
    }
    for (i, value) in [momentary, short_term].into_iter().enumerate() {
        let r = bar_rects[2 + i];
        painter.rect_filled(r, 2.0, Color32::from_rgb(12, 13, 17));
        if value.is_finite() {
            draw_zoned_bar(&painter, r, value, &lufs_zones, 0.95);
        }
        let ty = meter_y(s.lufs_target, r);
        painter.line_segment([pos2(r.left(), ty), pos2(r.right(), ty)], stroke(1.0, YELLOW));
    }

    let labels = ["L", "R", "M", "S"];
    let values = [
        fmt_db(levels.hold_db[0]),
        fmt_db(levels.hold_db[1]),
        fmt_db(momentary),
        fmt_db(short_term),
    ];
    for i in 0..4 {
        let cx = bar_rects[i].center().x;
        small_text(&painter, pos2(cx, bars.bottom() + 3.0), Align2::CENTER_TOP, labels[i], TEXT);
        small_text(&painter, pos2(cx, bars.bottom() + 15.0), Align2::CENTER_TOP, &values[i], TEXT_DIM);
    }
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().color(ACCENT));
    ui.separator();
}

fn draw_settings(ui: &mut Ui, rect: Rect, st: &mut EditorState, s: &mut VizSettings) {
    ui.painter_at(rect).rect_filled(rect, 6.0, PANEL);
    ui.painter_at(rect)
        .rect_stroke(rect, 6.0, stroke(1.0, BORDER), StrokeKind::Inside);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(8.0))
            .layout(Layout::top_down(Align::Min)),
    );
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.spacing_mut().slider_width = 100.0;
            section(ui, "Spectrum");
            ComboBox::from_label("FFT size")
                .selected_text(s.fft_size.to_string())
                .show_ui(ui, |ui| {
                    for n in [1024usize, 2048, 4096, 8192, 16384, 32768] {
                        ui.selectable_value(&mut s.fft_size, n, n.to_string());
                    }
                });
            ComboBox::from_label("Channels")
                .selected_text(s.spectrum_channels.label())
                .show_ui(ui, |ui| {
                    for mode in ChannelMode::ALL {
                        ui.selectable_value(&mut s.spectrum_channels, mode, mode.label());
                    }
                });
            ui.add(
                Slider::new(&mut s.slope_db_per_oct, 0.0..=6.0)
                    .step_by(0.5)
                    .text("Slope dB/oct"),
            );
            ui.add(
                Slider::new(&mut s.spectrum_decay_db_per_s, 5.0..=300.0)
                    .logarithmic(true)
                    .text("Decay dB/s"),
            );
            ui.add(Slider::new(&mut s.spectrum_min_db, -150.0..=-30.0).text("Floor dB"));
            ui.add(Slider::new(&mut s.spectrum_max_db, -40.0..=24.0).text("Ceiling dB"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.spectrum_peak_hold, "Peak hold");
                if ui.small_button("Clear").clicked() {
                    st.analyzer.spectrum.reset_peaks();
                }
            });

            section(ui, "Spectrogram");
            ui.add(
                Slider::new(&mut s.spectrogram_speed, 15.0..=300.0)
                    .logarithmic(true)
                    .text("Speed col/s"),
            );
            ui.add(Slider::new(&mut s.spectrogram_min_db, -150.0..=-30.0).text("Floor dB"));
            ui.add(Slider::new(&mut s.spectrogram_max_db, -60.0..=12.0).text("Ceiling dB"));

            section(ui, "Waveform");
            ui.add(
                Slider::new(&mut s.waveform_seconds, 0.5..=30.0)
                    .logarithmic(true)
                    .text("Length s"),
            );
            ui.checkbox(&mut s.waveform_band_colors, "Color by frequency band");

            section(ui, "Oscilloscope");
            ui.add(
                Slider::new(&mut s.scope_ms, 2.0..=500.0)
                    .logarithmic(true)
                    .text("Window ms"),
            );
            ui.checkbox(&mut s.scope_trigger, "Zero-crossing trigger");

            section(ui, "Stereo");
            ui.checkbox(&mut s.gonio_auto_gain, "Goniometer auto gain");

            section(ui, "Levels & loudness");
            ui.add(
                Slider::new(&mut s.rms_window_ms, 50.0..=3000.0)
                    .logarithmic(true)
                    .text("RMS window ms"),
            );
            ui.add(Slider::new(&mut s.peak_hold_s, 0.0..=10.0).text("Peak hold s"));
            ui.add(
                Slider::new(&mut s.lufs_target, -36.0..=0.0)
                    .step_by(0.5)
                    .text("Target LUFS"),
            );
            ui.horizontal_wrapped(|ui| {
                for (label, value) in [
                    ("Streaming -14", -14.0),
                    ("Apple -16", -16.0),
                    ("EBU -23", -23.0),
                    ("ATSC -24", -24.0),
                ] {
                    if ui.small_button(label).clicked() {
                        s.lufs_target = value;
                    }
                }
            });
            ui.add(
                Slider::new(&mut s.loudness_history_s, 10.0..=600.0)
                    .logarithmic(true)
                    .text("History s"),
            );

            ui.add_space(10.0);
            if ui.button("Reset all settings").clicked() {
                *s = VizSettings::default();
            }
        });

    if s.spectrum_max_db < s.spectrum_min_db + 12.0 {
        s.spectrum_max_db = s.spectrum_min_db + 12.0;
    }
    if s.spectrogram_max_db < s.spectrogram_min_db + 12.0 {
        s.spectrogram_max_db = s.spectrogram_min_db + 12.0;
    }
}
