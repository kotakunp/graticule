use crate::settings::MeterScale;
use crate::theme::FontChoice;
use crate::ui::draw::{self, stroke, with_alpha, Pal};
use crate::ui::ModuleCtx;
use crate::util::{fmt_db, fmt_db_signed, fmt_duration};
use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Rect, Response, Ui};
use std::sync::atomic::Ordering;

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

pub(super) fn integrated_color(pal: &Pal, v: f32, target: f32) -> Color32 {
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
        let plot = Rect::from_min_max(
            pos2(area.left() + 22.0, area.top() + clip_space * 0.0),
            pos2(area.right() - clip_space - 2.0, area.bottom() - scale_space),
        );
        let h = ((plot.height() - 3.0 * (n - 1.0)) / n).max(3.0);
        for (i, b) in bars.iter().enumerate() {
            let y = plot.top() + i as f32 * (h + 3.0);
            let r = Rect::from_min_max(pos2(plot.left(), y), pos2(plot.right(), y + h));
            draw::level_bar(p, pal, r, b.value, min, max, &b.zones, false, bg);
            if let Some(v) = b.inner {
                let rr = r.shrink2(vec2(0.0, h * 0.3));
                let t = ((v - min) / (max - min)).clamp(0.0, 1.0);
                p.rect_filled(
                    Rect::from_min_max(rr.min, pos2(rr.left() + t * rr.width(), rr.bottom())),
                    0.0,
                    with_alpha(Color32::WHITE, 0.35),
                );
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
        let plot = Rect::from_min_max(
            pos2(area.left() + scale_space, area.top() + clip_space + 2.0),
            pos2(area.right(), area.bottom() - label_space),
        );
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
                p.rect_filled(
                    Rect::from_min_max(pos2(rr.left(), rr.bottom() - t * rr.height()), rr.max),
                    0.0,
                    with_alpha(Color32::WHITE, 0.35),
                );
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
    let paused =
        s.pause_when_stopped && mc.src.transport.available.load(Ordering::Relaxed) && !mc.src.transport.playing.load(Ordering::Relaxed);
    let scale_name = if s.scale == MeterScale::Dbfs { String::new() } else { format!("  ·  {}", s.scale.label()) };
    draw::title(&p, rect, pal, &format!("LOUDNESS{}{}", scale_name, if paused { "  ·  paused" } else { "" }));
    let mut body = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0));
    let target = s.target_lufs;

    if s.show_readout {
        let mut rows: Vec<(&str, String, &str, Color32, bool)> =
            vec![("INTEGRATED", fmt_db(l.integrated), "LUFS", integrated_color(pal, l.integrated, target), true)];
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
        rows.push((
            "vs target",
            if l.integrated.is_finite() && l.integrated > -150.0 { fmt_db_signed(l.integrated - target) } else { "-".into() },
            "LU",
            pal.dim,
            false,
        ));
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
            readout_row(
                &p,
                pal,
                Rect::from_min_size(pos2(readout_area.left(), y), vec2(readout_area.width(), h)),
                label,
                value,
                unit,
                color,
                big,
            );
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
