use crate::ui::draw::{self, stroke, with_alpha};
use crate::ui::ModuleCtx;
use crate::util::{fmt_db, fmt_duration};
use egui::{pos2, vec2, Align2, Color32, Id, Pos2, Rect, Response, Ui};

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
        draw::small(
            &p,
            pos2(x, plot.bottom() + 2.0),
            Align2::CENTER_TOP,
            if t == 0.0 { "now".to_owned() } else { format!("-{}", fmt_duration(t as f64).trim_end_matches(".0")) },
            pal.dim,
        );
        t += step;
    }
    // Legend.
    let mut lx = plot.left() + 4.0;
    for (on, name, c) in
        [(hs.show_momentary, "M", pal.secondary), (hs.show_short_term, "S", pal.primary), (hs.show_integrated, "I", pal.good)]
    {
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
