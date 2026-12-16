use super::draw::{self, stroke, with_alpha, Pal};
use super::ModuleCtx;
use crate::theme::{FontChoice, VuFace};
use crate::settings::{MeterScale, ModuleKind, RmsMode, Signal, VuChannel, VuKind};
use crate::tools::{dragout, recorder, report};
use crate::util::{fmt_db, fmt_db_signed, fmt_duration, fmt_freq_precise, NOTE_NAMES};
use egui::{pos2, vec2, Align, Align2, Color32, FontId, Id, Layout, Mesh, Painter, Pos2, Rect, Response, RichText, Shape, Ui, UiBuilder};
use std::sync::atomic::Ordering;

// ---------------------------------------------------------------------------------------------
// Loudness

fn peak_zones(pal: &Pal, scale: MeterScale) -> Vec<(f32, Color32)> {
    match scale {
        MeterScale::Dbfs => vec![(-6.0, pal.good), (-1.0, pal.warn), (0.0, pal.bad)],
        k => {
            let zero = -k.offset();
            vec![(zero, pal.good), (zero + 4.0, pal.warn), (0.0, pal.bad)]
        }
    }
}

fn lufs_zones(pal: &Pal, target: f32) -> Vec<(f32, Color32)> {
    vec![(target, pal.good), (target + 3.0, pal.warn), (0.0, pal.bad)]
}

fn integrated_color(pal: &Pal, v: f32, target: f32) -> Color32 {
    if !v.is_finite() || v < -150.0 {
        pal.dim
    } else if v > target + 1.0 {
        pal.bad
    } else if v < target - 1.0 {
        pal.warn
    } else {
        pal.good
    }
}

struct Bar {
    label: String,
    value: f32,
    inner: Option<f32>,
    hold: Option<f32>,
    clipped: bool,
    zones: Vec<(f32, Color32)>,
    marker: Option<f32>,
}

/// Draws a group of meter bars with a shared scale; returns the clip-indicator rects.
#[allow(clippy::too_many_arguments)]
fn bar_group(p: &Painter, pal: &Pal, area: Rect, bars: &[Bar], min: f32, max: f32, offset: f32, horizontal: bool) -> Vec<Rect> {
    let mut clips = Vec::new();
    if bars.is_empty() || area.width() < 8.0 || area.height() < 8.0 {
        return clips;
    }
    let bg = pal.well(0.4);
    let n = bars.len() as f32;
    let label_space = 12.0;
    let clip_space = 7.0;
    let scale_space = if horizontal { 12.0 } else { 26.0 };
    if horizontal {
        let plot = Rect::from_min_max(pos2(area.left() + 22.0, area.top() + clip_space * 0.0), pos2(area.right() - clip_space - 2.0, area.bottom() - scale_space));
        let h = ((plot.height() - 3.0 * (n - 1.0)) / n).max(3.0);
        for (i, b) in bars.iter().enumerate() {
            let y = plot.top() + i as f32 * (h + 3.0);
            let r = Rect::from_min_max(pos2(plot.left(), y), pos2(plot.right(), y + h));
            draw::level_bar(p, pal, r, b.value, min, max, &b.zones, false, bg);
            if let Some(v) = b.inner {
                let rr = r.shrink2(vec2(0.0, h * 0.3));
                let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
                p.rect_filled(Rect::from_min_max(rr.min, pos2(rr.left() + t * rr.width(), rr.bottom())), 0.0, with_alpha(Color32::WHITE, 0.35));
            }
            if let Some(hv) = b.hold {
                let t = ((hv - min) / (max - min)).clamp(0.0, 1.0);
                let x = r.left() + t * r.width();
                p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], stroke(2.0, pal.text));
            }
            if let Some(m) = b.marker {
                let t = ((m - min) / (max - min)).clamp(0.0, 1.0);
                let x = r.left() + t * r.width();
                p.line_segment([pos2(x, r.top() - 1.0), pos2(x, r.bottom() + 1.0)], stroke(1.0, pal.warn));
            }
            let clip = Rect::from_min_size(pos2(r.right() + 2.0, r.top()), vec2(clip_space, h));
            p.rect_filled(clip, 1.0, if b.clipped { pal.bad } else { bg });
            clips.push(clip);
            draw::small(p, pos2(area.left(), r.center().y), Align2::LEFT_CENTER, &b.label, pal.dim);
        }
        let step = crate::util::nice_step((max - min) / (plot.width() / 34.0).max(1.0)).max(1.0);
        let mut d = (min / step).ceil() * step;
        while d <= max + 0.01 {
            let x = plot.left() + (d - min) / (max - min) * plot.width();
            draw::small(p, pos2(x, plot.bottom() + 1.0), Align2::CENTER_TOP, format!("{:.0}", d + offset), pal.dim);
            d += step;
        }
    } else {
        let plot = Rect::from_min_max(pos2(area.left() + scale_space, area.top() + clip_space + 2.0), pos2(area.right(), area.bottom() - label_space));
        let w = ((plot.width() - 3.0 * (n - 1.0)) / n).clamp(3.0, 28.0);
        let total = w * n + 3.0 * (n - 1.0);
        let x0 = plot.left() + (plot.width() - total) / 2.0;
        for (i, b) in bars.iter().enumerate() {
            let x = x0 + i as f32 * (w + 3.0);
            let r = Rect::from_min_max(pos2(x, plot.top()), pos2(x + w, plot.bottom()));
            draw::level_bar(p, pal, r, b.value, min, max, &b.zones, true, bg);
            if let Some(v) = b.inner {
                let rr = r.shrink2(vec2(w * 0.3, 0.0));
                let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
                p.rect_filled(Rect::from_min_max(pos2(rr.left(), rr.bottom() - t * rr.height()), rr.max), 0.0, with_alpha(Color32::WHITE, 0.35));
            }
            if let Some(hv) = b.hold {
                let y = draw::db_to_y(hv, min, max, r);
                p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], stroke(2.0, pal.text));
            }
            if let Some(m) = b.marker {
                let y = draw::db_to_y(m, min, max, r);
                p.line_segment([pos2(r.left() - 1.0, y), pos2(r.right() + 1.0, y)], stroke(1.0, pal.warn));
            }
            let clip = Rect::from_min_size(pos2(r.left(), area.top()), vec2(w, clip_space));
            p.rect_filled(clip, 1.0, if b.clipped { pal.bad } else { bg });
            clips.push(clip);
            draw::small(p, pos2(r.center().x, plot.bottom() + 1.0), Align2::CENTER_TOP, &b.label, pal.dim);
        }
        let step = crate::util::nice_step((max - min) / (plot.height() / 22.0).max(1.0)).max(1.0);
        let mut d = (min / step).ceil() * step;
        while d <= max + 0.01 {
            let y = draw::db_to_y(d, min, max, plot);
            p.line_segment([pos2(x0 - 4.0, y), pos2(x0 - 1.0, y)], stroke(1.0, pal.grid_strong));
            draw::small(p, pos2(x0 - 5.0, y), Align2::RIGHT_CENTER, format!("{:.0}", d + offset), pal.dim);
            d += step;
        }
    }
    clips
}

fn readout_row(p: &Painter, pal: &Pal, r: Rect, label: &str, value: String, unit: &str, color: Color32, big: bool) {
    let vsize = if big { (r.height() * 0.62).clamp(12.0, 34.0) } else { (r.height() * 0.62).clamp(10.0, 15.0) };
    let label_font = if pal.look.title_font == FontChoice::Default { FontId::proportional(10.0) } else { draw::font_display(pal, 10.5) };
    let lr = p.text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, label, label_font, pal.dim);
    // Shrink the value so it never runs into the label in narrow columns.
    let room = (r.right() - 30.0 - lr.right() - 8.0).max(0.0);
    let font = |sz: f32| if big { draw::font_numerals(pal, sz) } else { FontId::monospace(sz) };
    let mut size = vsize;
    let mut galley = p.layout_no_wrap(value.clone(), font(size), color);
    if galley.size().x > room && galley.size().x > 0.0 {
        size = (size * room / galley.size().x).max(8.0);
        galley = p.layout_no_wrap(value.clone(), font(size), color);
    }
    let anchor = pos2(r.right() - 30.0, r.center().y);
    let vr = Align2::RIGHT_CENTER.anchor_size(anchor, galley.size());
    if pal.look.lcd_readouts && big {
        // Seven-segment window with the unlit segments showing through.
        let win = Rect::from_min_max(pos2(vr.left() - 4.0, vr.top() + 1.0), pos2(vr.right() + 3.0, vr.bottom() - 1.0));
        p.rect_filled(win, 2.0, Color32::from_rgb(10, 9, 7));
        p.rect_stroke(win, 2.0, stroke(1.0, Color32::from_black_alpha(200)), egui::StrokeKind::Inside);
        let ghost: String = value.chars().map(|c| if c.is_ascii_digit() || c == '-' || c == '+' { '8' } else { c }).collect();
        let g = p.layout_no_wrap(ghost, font(size), draw::fade(color, 0.06));
        let gr = Align2::RIGHT_CENTER.anchor_size(anchor, g.size());
        p.galley(gr.min, g, draw::fade(color, 0.06));
    }
    if pal.glow > 0.3 && big && !pal.light && !pal.look.lcd_readouts {
        draw::radial(p, vr.center(), vr.size() * vec2(0.75, 0.9), draw::fade(color, 0.10 * pal.glow), draw::fade(color, 0.0));
    }
    p.galley(vr.min, galley, color);
    p.text(pos2(vr.right() + 3.0, vr.bottom() - 2.0), Align2::LEFT_BOTTOM, unit, FontId::proportional(9.0), pal.dim);
}
pub fn draw_loudness(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.loudness;
    let lv = &mc.an.levels;
    let l = &lv.loudness;
    let p = ui.painter_at(rect);
    let paused = s.pause_when_stopped && mc.src.transport.available.load(Ordering::Relaxed) && !mc.src.transport.playing.load(Ordering::Relaxed);
    let scale_name = if s.scale == MeterScale::Dbfs { String::new() } else { format!("  ·  {}", s.scale.label()) };
    draw::title(&p, rect, pal, &format!("LOUDNESS{}{}", scale_name, if paused { "  ·  paused" } else { "" }));
    let mut body = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0));
    let target = s.target_lufs;

    if s.show_readout {
        let mut rows: Vec<(&str, String, &str, Color32, bool)> = vec![(
            "INTEGRATED",
            fmt_db(l.integrated),
            "LUFS",
            integrated_color(pal, l.integrated, target),
            true,
        )];
        rows.push(("Short-term", fmt_db(l.short_term), "LUFS", pal.text, false));
        rows.push(("Momentary", fmt_db(l.momentary), "LUFS", pal.text, false));
        rows.push(("Range", format!("{:.1}", l.range.max(0.0)), "LU", pal.text, false));
        let tp_color = if l.true_peak > -1.0 { pal.bad } else { pal.text };
        rows.push(("True peak", fmt_db(l.true_peak), "dBTP", tp_color, false));
        if s.show_psr_plr {
            rows.push(("PSR", fmt_db(lv.psr), "dB", pal.text, false));
            rows.push(("PLR", fmt_db(l.plr()), "dB", pal.text, false));
        }
        if s.show_crest {
            rows.push(("Crest", format!("{:.1}", lv.crest_db), "dB", pal.text, false));
        }
        rows.push(("vs target", if l.integrated.is_finite() && l.integrated > -150.0 { fmt_db_signed(l.integrated - target) } else { "-".into() }, "LU", pal.dim, false));
        rows.push(("Time", fmt_duration(l.measured_s as f64), "", pal.dim, false));

        let horizontal_layout = s.horizontal || body.width() > body.height() * 1.4;
        let readout_area = if horizontal_layout {
            let w = (body.width() * 0.42).clamp(120.0, 240.0);
            let (left, rest) = draw::split_left(body, w, 10.0);
            body = rest;
            left
        } else {
            let want = 34.0 + (rows.len() - 1) as f32 * 16.0;
            let h = want.min(body.height() * 0.55);
            let (top, rest) = draw::split_top(body, h, 8.0);
            body = rest;
            top
        };
        let big_h = (readout_area.height() * 0.24).clamp(20.0, 40.0);
        let small_h = ((readout_area.height() - big_h) / (rows.len() - 1) as f32).clamp(8.0, 18.0);
        let mut y = readout_area.top();
        for (i, (label, value, unit, color, big)) in rows.into_iter().enumerate() {
            let h = if i == 0 { big_h } else { small_h };
            if y + h > readout_area.bottom() + 0.5 {
                break;
            }
            readout_row(&p, pal, Rect::from_min_size(pos2(readout_area.left(), y), vec2(readout_area.width(), h)), label, value, unit, color, big);
            y += h;
        }
    }

    let offset = s.scale.offset();
    let min = s.meter_min_db;
    let mut bars = Vec::new();
    if s.show_peak_bars {
        if !lv.surround.is_empty() {
            for c in &lv.surround {
                bars.push(Bar {
                    label: c.name.to_owned(),
                    value: c.peak,
                    inner: Some(c.rms),
                    hold: None,
                    clipped: c.clipped,
                    zones: peak_zones(pal, s.scale),
                    marker: None,
                });
            }
        } else {
            for (ch, name) in ["L", "R"].iter().enumerate() {
                bars.push(Bar {
                    label: (*name).to_owned(),
                    value: lv.peak_db[ch],
                    inner: Some(lv.rms_db[ch]),
                    hold: Some(lv.hold_db[ch]),
                    clipped: lv.clipped[ch],
                    zones: peak_zones(pal, s.scale),
                    marker: if s.scale != MeterScale::Dbfs { Some(-offset) } else { None },
                });
            }
        }
    }
    let peak_bar_count = bars.len();
    let mut lufs_bars = Vec::new();
    if s.show_lufs_bars {
        for (label, v) in [("M", l.momentary), ("S", l.short_term), ("I", l.integrated)] {
            lufs_bars.push(Bar {
                label: label.to_owned(),
                value: v,
                inner: None,
                hold: None,
                clipped: false,
                zones: lufs_zones(pal, target),
                marker: Some(target),
            });
        }
    }
    let horizontal = s.horizontal;
    let total = (peak_bar_count + lufs_bars.len()).max(1) as f32;
    let (peak_area, lufs_area) = if lufs_bars.is_empty() {
        (body, Rect::NOTHING)
    } else if bars.is_empty() {
        (Rect::NOTHING, body)
    } else if horizontal {
        let h = body.height() * peak_bar_count as f32 / total;
        draw::split_top(body, h, 6.0)
    } else {
        let w = body.width() * peak_bar_count as f32 / total;
        draw::split_left(body, w, 6.0)
    };
    let mut clips = bar_group(&p, pal, peak_area, &bars, min, 0.0, offset, horizontal);
    clips.truncate(peak_bar_count);
    bar_group(&p, pal, lufs_area, &lufs_bars, min, 0.0, 0.0, horizontal);
    if !lufs_bars.is_empty() && lufs_area.width() > 30.0 {
        draw::small(&p, pos2(lufs_area.right(), lufs_area.top() - 1.0), Align2::RIGHT_BOTTOM, "LUFS", pal.dim);
    }

    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if clips.iter().any(|c| c.expand(3.0).contains(pos)) {
                mc.an.levels.clipped = [false; 2];
                mc.src.clear_clips.store(true, Ordering::Relaxed);
            }
        }
    }
    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if peak_area.contains(pos) || lufs_area.contains(pos) {
                let lv = &mc.an.levels;
                let text = format!(
                    "peak   L {}  R {} dB\nhold   L {}  R {} dB\nrms    L {}  R {} dB ({:.0} ms)\nmax    peak {}  rms {} dB\nsample peak {} dBFS\nclick a clip light to clear it",
                    fmt_db(lv.peak_db[0]),
                    fmt_db(lv.peak_db[1]),
                    fmt_db(lv.hold_db[0]),
                    fmt_db(lv.hold_db[1]),
                    fmt_db(lv.rms_db[0]),
                    fmt_db(lv.rms_db[1]),
                    lv.rms_window_s * 1000.0,
                    fmt_db(lv.peak_max_db),
                    fmt_db(lv.rms_max_db),
                    fmt_db(lv.loudness.sample_peak),
                );
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// VU / PPM

struct VuScale {
    min: f32,
    max: f32,
    ticks: Vec<(f32, String)>,
    red_from: f32,
    /// Reading offset relative to the calibration level.
    reference: f32,
    unit: &'static str,
    linear_voltage: bool,
}

fn vu_scale(kind: VuKind) -> VuScale {
    let t = |v: &[f32]| v.iter().map(|&x| (x, if x > 0.0 { format!("+{x:.0}") } else { format!("{x:.0}") })).collect::<Vec<_>>();
    match kind {
        VuKind::Vu => VuScale {
            min: -20.0,
            max: 3.0,
            ticks: t(&[-20.0, -10.0, -7.0, -5.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0]),
            red_from: 0.0,
            reference: 0.0,
            unit: "VU",
            linear_voltage: true,
        },
        VuKind::PpmBbc => VuScale {
            min: -14.0,
            max: 12.0,
            ticks: vec![
                (-14.0, "1".into()),
                (-8.0, "2".into()),
                (-4.0, "3".into()),
                (0.0, "4".into()),
                (4.0, "5".into()),
                (8.0, "6".into()),
                (12.0, "7".into()),
            ],
            red_from: 8.0,
            reference: 0.0,
            unit: "dB rel. 4",
            linear_voltage: false,
        },
        VuKind::PpmEbu => VuScale {
            min: -12.0,
            max: 12.0,
            ticks: (-6..=6).map(|i| {
                let v = i as f32 * 2.0;
                (v, if i == 0 { "TEST".to_owned() } else { format!("{:+.0}", v) })
            }).collect(),
            red_from: 9.0,
            reference: 0.0,
            unit: "dB rel. TEST",
            linear_voltage: false,
        },
        VuKind::PpmDin => VuScale {
            min: -50.0,
            max: 5.0,
            ticks: t(&[-50.0, -40.0, -30.0, -20.0, -10.0, -5.0, 0.0, 5.0]),
            red_from: 0.0,
            reference: 9.0,
            unit: "dB",
            linear_voltage: false,
        },
        VuKind::PpmNordic => VuScale {
            min: -36.0,
            max: 12.0,
            ticks: (-6..=2).map(|i| {
                let v = i as f32 * 6.0;
                (v, if i == 0 { "TEST".to_owned() } else { format!("{:+.0}", v) })
            }).collect(),
            red_from: 9.0,
            reference: 0.0,
            unit: "dB rel. TEST",
            linear_voltage: false,
        },
    }
}

fn vu_t(sc: &VuScale, v: f32) -> f32 {
    let v = v.clamp(sc.min - 2.0, sc.max + 0.5);
    if sc.linear_voltage {
        let g = |d: f32| 10f32.powf(d / 20.0);
        ((g(v) - g(sc.min)) / (g(sc.max) - g(sc.min))).clamp(-0.03, 1.02)
    } else {
        ((v - sc.min) / (sc.max - sc.min)).clamp(-0.03, 1.02)
    }
}

#[allow(clippy::too_many_arguments)]
fn vu_face(p: &Painter, pal: &Pal, r: Rect, sc: &VuScale, value: f32, label: &str, led: bool, clip: bool, classic: bool) {
    let k = pal.brightness;
    let cream = draw::scale_color(Color32::from_rgb(236, 222, 176), k);
    let kind = match pal.look.vu_face {
        VuFace::Auto if classic => VuFace::Cream,
        VuFace::Auto => VuFace::Dark,
        f => f,
    };
    let (face, ink, red, needle) = match kind {
        VuFace::Phosphor => (draw::shade(pal.panel, -0.2), pal.primary, pal.warn, draw::shade(pal.primary, 0.45)),
        VuFace::Neon => (draw::shade(pal.panel, -0.25), pal.dim, pal.bad, pal.primary),
        VuFace::Cream => (cream, draw::scale_color(Color32::from_rgb(34, 28, 20), k), draw::scale_color(Color32::from_rgb(196, 44, 30), k), draw::scale_color(Color32::from_rgb(24, 20, 16), k)),
        VuFace::Paper => (pal.panel, pal.text, pal.secondary, pal.secondary),
        VuFace::Dark | VuFace::Auto => (
            draw::scale_color(Color32::from_rgb(14, 15, 18), k),
            draw::scale_color(Color32::from_rgb(235, 235, 235), k),
            draw::scale_color(Color32::from_rgb(200, 40, 30), k),
            draw::scale_color(Color32::from_rgb(255, 240, 120), k),
        ),
    };
    let round = if kind == VuFace::Paper || pal.rounding < 0.5 { 0.0 } else { pal.rounding.clamp(3.0, 8.0) };
    match kind {
        VuFace::Cream => {
            // Backlit cream face behind a dark bezel.
            p.rect_filled(r.expand(2.0), round + 1.0, Color32::from_black_alpha(200));
            p.rect_filled(r, round, draw::shade(cream, -0.18));
            draw::radial(p, pos2(r.center().x, r.top() + r.height() * 0.62), vec2(r.width() * 0.5, r.height() * 0.38), draw::shade(cream, 0.12), draw::fade(draw::shade(cream, -0.18), 0.0));
        }
        VuFace::Paper => {
            p.rect_filled(r, 0.0, face);
            p.rect_stroke(r, 0.0, stroke(1.5, pal.text), egui::StrokeKind::Inside);
        }
        _ => {
            p.rect_filled(r, round, face);
            p.rect_stroke(r, round, stroke(1.0, pal.border), egui::StrokeKind::Inside);
        }
    }
    let span = 50f32.to_radians();
    let radius = ((r.width() * 0.5 - 14.0) / span.sin()).min(r.height() - 34.0).max(10.0);
    let pivot = pos2(r.center().x, r.top() + 22.0 + radius);
    let at = |t: f32, rr: f32| -> Pos2 {
        let a = -span + t * 2.0 * span;
        pivot + vec2(a.sin(), -a.cos()) * rr
    };
    let n = 64;
    let arc = |t0: f32, t1: f32, rr: f32| -> Vec<Pos2> { (0..=n).map(|i| at(t0 + (t1 - t0) * i as f32 / n as f32, rr)).collect() };
    let red_t = vu_t(sc, sc.red_from);
    let t = vu_t(sc, value);
    let heavy = kind == VuFace::Paper;
    draw::trace(p, pal, arc(0.0, red_t, radius * 0.86), if heavy { 2.5 } else { 1.5 }, ink);
    draw::trace(p, pal, arc(red_t, 1.0, radius * 0.86), 4.0, red);
    if kind == VuFace::Neon && t > 0.0 {
        // The swept part of the scale lights up behind the needle.
        draw::trace(p, pal, arc(0.0, t.min(1.0), radius * 0.80), 3.0, draw::fade(pal.primary, 0.85));
    }
    let label_font = |sz: f32| if pal.look.title_font == FontChoice::Default { FontId::proportional(sz) } else { draw::font_display(pal, sz) };
    for (v, label) in &sc.ticks {
        let tt = vu_t(sc, *v);
        let major = !label.is_empty();
        p.line_segment([at(tt, radius * 0.86), at(tt, radius * if major { 0.93 } else { 0.9 })], stroke(if heavy { 1.6 } else { 1.2 }, if *v >= sc.red_from && *v > sc.min { red } else { ink }));
        p.text(at(tt, radius * 1.0), Align2::CENTER_CENTER, label, label_font((radius * 0.085).clamp(8.0, 12.0)), if *v > sc.red_from { red } else { ink });
    }
    p.text(pos2(r.center().x, pivot.y - radius * 0.42), Align2::CENTER_CENTER, sc.unit, label_font((radius * 0.13).clamp(9.0, 18.0)), ink);
    p.text(r.left_bottom() + vec2(6.0, -4.0), Align2::LEFT_BOTTOM, label, label_font(11.0), ink);
    let tip = at(t, radius * 0.95);
    let base = at(t, radius * 0.25);
    if kind == VuFace::Cream {
        p.line_segment([base + vec2(2.0, 3.0), tip + vec2(2.0, 3.0)], stroke(2.0, Color32::from_black_alpha(45)));
    }
    let nw = match kind {
        VuFace::Paper => 2.2,
        VuFace::Cream => 1.4,
        _ => 1.6,
    };
    draw::trace(p, pal, vec![base, tip], nw, needle);
    if kind == VuFace::Cream {
        // Needle pivot cover.
        let pc = pos2(r.center().x, r.bottom() - 2.0);
        let half = (r.width() * 0.18).min(40.0);
        p.add(Shape::convex_polygon(
            vec![pos2(pc.x - half, pc.y), pos2(pc.x - half * 0.55, pc.y - 12.0), pos2(pc.x + half * 0.55, pc.y - 12.0), pos2(pc.x + half, pc.y)],
            Color32::from_rgb(26, 22, 18),
            stroke(1.0, Color32::from_black_alpha(200)),
        ));
    }
    // Indicators.
    let led_c = if led { red } else { draw::mix(face, Color32::BLACK, 0.25) };
    if led && pal.glow > 0.0 {
        p.circle_filled(r.right_top() + vec2(-12.0, 12.0), 8.0, draw::fade(red, 0.25 * pal.glow));
    }
    p.circle_filled(r.right_top() + vec2(-12.0, 12.0), 4.0, led_c);
    p.text(r.right_top() + vec2(-20.0, 12.0), Align2::RIGHT_CENTER, "PEAK", FontId::proportional(8.5), ink);
    if clip {
        p.text(r.right_bottom() + vec2(-6.0, -4.0), Align2::RIGHT_BOTTOM, "CLIP", FontId::proportional(10.0), red);
    }
    let reading = if value < sc.min - 1.5 { "-inf".to_owned() } else { format!("{value:+.1}") };
    let reading_color = if kind == VuFace::Cream { draw::scale_color(Color32::from_rgb(232, 221, 194), k) } else { ink };
    p.text(pos2(r.center().x, r.bottom() - 4.0), Align2::CENTER_BOTTOM, reading, FontId::monospace(if kind == VuFace::Cream { 9.5 } else { 11.0 }), reading_color);
}
pub fn draw_vu(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.vu;
    let vu = &mc.an.vu;
    let p = ui.painter_at(rect);
    draw::title(&p, rect, pal, &format!("{}  ·  {:.0} dBFS = 0", s.kind.label(), s.calibration_dbfs));
    let body = Rect::from_min_max(rect.min + vec2(6.0, 20.0), rect.max - vec2(6.0, 6.0));
    let sc = vu_scale(s.kind);
    let rel = |i: usize| vu.reading_db[i] - s.calibration_dbfs - sc.reference;
    let needles: Vec<(f32, &str, bool, bool)> = match s.channel {
        VuChannel::Stereo => vec![(rel(0), "L", vu.led[0] > 0.0, vu.clip[0] > 0.0), (rel(1), "R", vu.led[1] > 0.0, vu.clip[1] > 0.0)],
        VuChannel::Left => vec![(rel(0), "L", vu.led[0] > 0.0, vu.clip[0] > 0.0)],
        VuChannel::Right => vec![(rel(1), "R", vu.led[1] > 0.0, vu.clip[1] > 0.0)],
        VuChannel::Mid => vec![(rel(2), "M", vu.led[2] > 0.0, vu.clip[2] > 0.0)],
        VuChannel::Side => vec![(rel(3), "S", vu.led[3] > 0.0, vu.clip[3] > 0.0)],
        VuChannel::LrMax => vec![(rel(0).max(rel(1)), "L/R", vu.led[0].max(vu.led[1]) > 0.0, vu.clip[0].max(vu.clip[1]) > 0.0)],
    };
    let n = needles.len() as f32;
    let side_by_side = body.width() / n > body.height() * 0.9 || body.height() / n < 70.0;
    let classic = s.kind == VuKind::Vu;
    for (i, (v, label, led, clip)) in needles.iter().enumerate() {
        let r = if side_by_side {
            let w = (body.width() - 6.0 * (n - 1.0)) / n;
            Rect::from_min_size(pos2(body.left() + i as f32 * (w + 6.0), body.top()), vec2(w, body.height()))
        } else {
            let h = (body.height() - 6.0 * (n - 1.0)) / n;
            Rect::from_min_size(pos2(body.left(), body.top() + i as f32 * (h + 6.0)), vec2(body.width(), h))
        };
        // Keep a sensible aspect ratio.
        let w = r.width().min(r.height() * 1.9);
        let h = r.height().min(r.width() * 0.75);
        let face = Rect::from_center_size(r.center(), vec2(w, h));
        if face.width() > 40.0 && face.height() > 40.0 {
            vu_face(&p, pal, face, &sc, *v, label, *led, *clip, classic);
        }
    }
    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if body.contains(pos) {
                let text = format!(
                    "L {} dBFS   R {} dBFS\nM {} dBFS   S {} dBFS\ncalibration {:.0} dBFS (sine peak)",
                    fmt_db(vu.reading_db[0]),
                    fmt_db(vu.reading_db[1]),
                    fmt_db(vu.reading_db[2]),
                    fmt_db(vu.reading_db[3]),
                    s.calibration_dbfs
                );
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tuner

pub fn draw_tuner(ui: &mut Ui, rect: Rect, _resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.tuner;
    let t = &mc.an.tuner;
    let p = ui.painter_at(rect);
    draw::title(&p, rect, pal, &format!("TUNER  ·  {}  ·  A4 = {:.1} Hz", s.signal.label(), s.a4_hz));
    let mut body = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0));
    let hist = if s.show_history && body.height() > 150.0 {
        let (top, bottom) = draw::split_bottom(body, (body.height() * 0.38).min(160.0), 6.0);
        body = top;
        Some(bottom)
    } else {
        None
    };
    let cents = t.cents_smoothed;
    let in_tune = cents.abs() < 5.0;
    let color = if t.midi.is_none() { pal.dim } else if in_tune { pal.good } else if cents.abs() < 15.0 { pal.warn } else { pal.bad };

    // Note name.
    let (note_r, rest) = draw::split_top(body, body.height() * 0.5, 4.0);
    let (name, octave) = match t.midi {
        Some(m) => {
            let n = m.round() as i32;
            (NOTE_NAMES[n.rem_euclid(12) as usize].to_owned(), format!("{}", n.div_euclid(12) - 1))
        }
        None => ("-".to_owned(), String::new()),
    };
    let size = (note_r.height() * 0.85).clamp(14.0, 96.0);
    let nr = p.text(note_r.center(), Align2::CENTER_CENTER, &name, draw::font_hero(pal, size), color);
    p.text(pos2(nr.right() + 2.0, nr.bottom() - size * 0.15), Align2::LEFT_BOTTOM, octave, draw::font_hero(pal, size * 0.4), color);
    if let Some(f) = t.freq {
        p.text(pos2(note_r.right(), note_r.top()), Align2::RIGHT_TOP, fmt_freq_precise(f), FontId::monospace(11.0), pal.text);
        p.text(pos2(note_r.right(), note_r.top() + 14.0), Align2::RIGHT_TOP, format!("{:+.1} cents", cents), FontId::monospace(11.0), color);
        p.text(pos2(note_r.left(), note_r.top()), Align2::LEFT_TOP, format!("confidence {:.0}%", t.confidence * 100.0), FontId::proportional(10.0), pal.dim);
    }

    // Cents meter.
    let meter = Rect::from_min_max(pos2(rest.left() + 10.0, rest.top() + 4.0), pos2(rest.right() - 10.0, rest.top() + (rest.height() * 0.45).clamp(14.0, 40.0)));
    let cx = |c: f32| meter.center().x + c.clamp(-50.0, 50.0) / 50.0 * meter.width() / 2.0;
    p.rect_filled(meter, 3.0, pal.well(0.35));
    p.rect_filled(Rect::from_min_max(pos2(cx(-5.0), meter.top()), pos2(cx(5.0), meter.bottom())), 0.0, with_alpha(pal.good, 0.25));
    for c in (-50..=50).step_by(10) {
        let x = cx(c as f32);
        let h = if c == 0 { meter.height() } else { meter.height() * 0.4 };
        p.line_segment([pos2(x, meter.bottom() - h), pos2(x, meter.bottom())], stroke(1.0, pal.grid_strong));
        if c % 25 == 0 || c == 0 {
            draw::small(&p, pos2(x, meter.bottom() + 2.0), Align2::CENTER_TOP, format!("{c:+}"), pal.dim);
        }
    }
    // Strobe: stripes drift at a speed proportional to the error.
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let id = Id::new("mb-tuner-strobe");
    let mut phase: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    if t.midi.is_some() {
        phase = (phase + cents * dt * 1.2).rem_euclid(1.0);
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, phase));
    let strobe = Rect::from_min_max(pos2(meter.left(), meter.bottom() + 16.0), pos2(meter.right(), (meter.bottom() + 16.0 + 10.0).min(rest.bottom())));
    if strobe.height() > 4.0 && t.midi.is_some() {
        let period = 24.0;
        let mut mesh = Mesh::default();
        let mut x = strobe.left() - period + phase * period;
        while x < strobe.right() {
            let a = x.max(strobe.left());
            let b = (x + period / 2.0).min(strobe.right());
            if b > a {
                draw::add_rect(&mut mesh, Rect::from_min_max(pos2(a, strobe.top()), pos2(b, strobe.bottom())), with_alpha(color, 0.7));
            }
            x += period;
        }
        p.add(mesh);
    }
    if t.midi.is_some() {
        let x = cx(cents);
        p.add(Shape::convex_polygon(
            vec![pos2(x, meter.bottom()), pos2(x - 5.0, meter.top() - 2.0), pos2(x + 5.0, meter.top() - 2.0)],
            color,
            stroke(1.0, pal.bg),
        ));
    } else {
        p.text(meter.center(), Align2::CENTER_CENTER, "play a note", FontId::proportional(11.0), pal.dim);
    }

    // History.
    if let Some(h) = hist {
        p.rect_filled(h, 3.0, pal.well(0.3));
        let center = t.midi.map(|m| m.round()).or_else(|| t.history.iter().rev().flatten().next().map(|m| m.round())).unwrap_or(60.0);
        let lo = center - 3.0;
        let hi = center + 3.0;
        let y = |m: f32| h.bottom() - (m - lo) / (hi - lo) * h.height();
        for n in (lo as i32)..=(hi as i32) {
            let yy = y(n as f32);
            p.line_segment([pos2(h.left(), yy), pos2(h.right(), yy)], stroke(1.0, if n as f32 == center { pal.grid_strong } else { pal.grid }));
            draw::small(&p, pos2(h.left() + 3.0, yy), Align2::LEFT_CENTER, format!("{}{}", NOTE_NAMES[n.rem_euclid(12) as usize], n.div_euclid(12) - 1), pal.dim);
        }
        let cap = 300.0;
        let n = t.history.len();
        let mut seg: Vec<Pos2> = Vec::new();
        for (i, m) in t.history.iter().enumerate() {
            let x = h.right() - (n - 1 - i) as f32 / cap * h.width();
            match m {
                Some(m) if *m > lo - 1.0 && *m < hi + 1.0 => seg.push(pos2(x, y(*m).clamp(h.top(), h.bottom()))),
                _ => {
                    if seg.len() > 1 {
                        draw::trace(&p, pal, std::mem::take(&mut seg), 1.5, pal.primary);
                    }
                    seg.clear();
                }
            }
        }
        if seg.len() > 1 {
            draw::trace(&p, pal, seg, 1.5, pal.primary);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Loudness history

pub fn draw_history(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let hs = &mc.s.history;
    let target = mc.s.loudness.target_lufs;
    let p = ui.painter_at(rect);
    let span = hs.span_s.max(5.0);
    draw::title(&p, rect, pal, &format!("LOUDNESS HISTORY  ·  {}", fmt_duration(span as f64)));
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 22.0), rect.max - vec2(8.0, 16.0));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    draw::db_grid(&p, pal, plot, hs.min_db, hs.max_db, true);
    let n = (span * crate::dsp::loudness::LOG_RATE_HZ) as usize;
    let log = mc.src.loudness.log.latest(n);
    let cap = n.max(1) as f32;
    // Entries arrive ten times a second; slide between them so the plot scrolls continuously.
    let written = mc.src.loudness.log.written();
    let now = ui.input(|i| i.time);
    let step_id = Id::new(("mb-history-step", rect.min.x as i32, rect.min.y as i32));
    let (last_written, since): (usize, f64) = ui.ctx().data(|d| d.get_temp(step_id)).unwrap_or((written, now));
    let since = if last_written != written { now } else { since };
    ui.ctx().data_mut(|d| d.insert_temp(step_id, (written, since)));
    let frac = if mc.frozen() { 0.0 } else { (((now - since) as f32) * crate::dsp::loudness::LOG_RATE_HZ).clamp(0.0, 1.0) };
    let x_of = |i: usize, len: usize| plot.right() - ((len - 1 - i) as f32 + frac) / cap * plot.width();
    let lp = p.with_clip_rect(plot.expand2(vec2(0.0, 2.0)).intersect(rect));
    let ty = draw::db_to_y(target, hs.min_db, hs.max_db, plot);
    draw::dashed(&p, &[pos2(plot.left(), ty), pos2(plot.right(), ty)], 1.0, with_alpha(pal.warn, 0.7), 6.0);
    draw::small(&p, pos2(plot.left() + 2.0, ty - 1.0), Align2::LEFT_BOTTOM, format!("target {target:.0}"), pal.warn);

    let len = log.len();
    type Getter = fn(&crate::dsp::loudness::LogEntry) -> f32;
    let series: [(bool, Getter, Color32, f32, bool); 3] = [
        (hs.show_momentary, |e| e.momentary, with_alpha(pal.secondary, 0.55), 1.0, false),
        (hs.show_short_term, |e| e.short_term, pal.primary, pal.line + 0.3, true),
        (hs.show_integrated, |e| e.integrated, pal.good, pal.line + 0.5, false),
    ];
    for (show, get, color, width, fill) in series {
        if !show {
            continue;
        }
        let flush = |seg: &mut Vec<Pos2>| {
            if seg.len() > 1 {
                if fill {
                    lp.add(draw::fill_under(seg, plot.bottom(), with_alpha(color, 0.18), with_alpha(color, 0.0)));
                }
                draw::trace(&lp, pal, std::mem::take(seg), width, color);
            }
            seg.clear();
        };
        let mut seg: Vec<Pos2> = Vec::new();
        for (i, e) in log.iter().enumerate() {
            let v = get(e);
            if v.is_finite() && v > -150.0 {
                seg.push(pos2(x_of(i, len), draw::db_to_y(v, hs.min_db, hs.max_db, plot)));
            } else {
                flush(&mut seg);
            }
        }
        flush(&mut seg);
    }
    // Time labels.
    let step = crate::util::nice_step(span / 6.0).max(1.0);
    let mut t = 0.0;
    while t <= span + 1e-3 {
        let x = plot.right() - t / span * plot.width();
        draw::small(&p, pos2(x, plot.bottom() + 2.0), Align2::CENTER_TOP, if t == 0.0 { "now".to_owned() } else { format!("-{}", fmt_duration(t as f64).trim_end_matches(".0")) }, pal.dim);
        t += step;
    }
    // Legend.
    let mut lx = plot.left() + 4.0;
    for (on, name, c) in [(hs.show_momentary, "M", pal.secondary), (hs.show_short_term, "S", pal.primary), (hs.show_integrated, "I", pal.good)] {
        if on {
            draw::small(&p, pos2(lx, plot.top() + 2.0), Align2::LEFT_TOP, name, c);
            lx += 14.0;
        }
    }

    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) && len > 0 {
                let ago = ((plot.right() - pos.x) / plot.width() * cap) as usize;
                if ago < len {
                    let e = log[len - 1 - ago];
                    p.line_segment([pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())], stroke(1.0, with_alpha(pal.text, 0.3)));
                    let text = format!(
                        "-{}\nM {} LUFS\nS {} LUFS\nI {} LUFS\nscroll to zoom",
                        fmt_duration(ago as f64 / 10.0),
                        fmt_db(e.momentary),
                        fmt_db(e.short_term),
                        fmt_db(e.integrated)
                    );
                    draw::readout(&p, pal, pos, rect, text);
                }
            }
        }
    }
    if resp.hovered() {
        let dy = ui.input(|i| i.raw_scroll_delta.y);
        if dy != 0.0 {
            let hs = &mut mc.s.history;
            hs.span_s = (hs.span_s * if dy > 0.0 { 0.8 } else { 1.25 }).clamp(10.0, 10_800.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Report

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
            Some(r) => vec![
                ("Duration", fmt_duration(r.duration_s)),
                ("Format", format!("{:.1} kHz, {} ch", r.sample_rate / 1000.0, r.channels)),
            ],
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
        egui::Grid::new("mb-platforms").num_columns(if can_preview { 6 } else { 5 }).striped(true).spacing(vec2(12.0, 3.0)).show(ui, |ui| {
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
                let gc = if r.gain < -0.05 { pal.warn } else if r.gain > 0.05 { pal.good } else { pal.text };
                ui.label(RichText::new(format!("{:+.1} dB", r.gain)).monospace().color(gc));
                ui.label(RichText::new(format!("{} dBTP", fmt_db(r.true_peak_after))).monospace().color(if r.over_limit { pal.bad } else { pal.text }));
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
        });
        if let Some(r) = &mc.st.offline_report {
            ui.add_space(4.0);
            log_chart(ui, pal, &r.log, target);
            histogram(ui, pal, &r.distribution, target);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Menus

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    match mc.module {
        ModuleKind::Loudness => {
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
                for (v, l) in [(-9.0f32, "-9 (club / loud)"), (-11.0, "-11"), (-14.0, "-14 (streaming)"), (-16.0, "-16 (Apple, podcast)"), (-23.0, "-23 (EBU R128)"), (-24.0, "-24 (ATSC A/85)"), (-27.0, "-27 (Netflix)")] {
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
        ModuleKind::Vu => {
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
        ModuleKind::Tuner => {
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
        ModuleKind::History => {
            let s = &mut mc.s.history;
            ui.menu_button("Time span", |ui| {
                for (v, l) in [(30.0f32, "30 s"), (60.0, "1 min"), (300.0, "5 min"), (600.0, "10 min"), (1800.0, "30 min"), (3600.0, "1 hour"), (10_800.0, "3 hours")] {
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
        ModuleKind::Report => {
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
                mc.st.settings_tab = super::settings_ui::tab_for(ModuleKind::Report);
                ui.close_menu();
            }
        }
        _ => {}
    }
}
