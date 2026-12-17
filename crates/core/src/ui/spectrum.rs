use super::draw::{self, stroke, with_alpha, Pal};
use super::ModuleCtx;
use crate::analysis::spectrum::CurveState;
use crate::dsp::{grid_band_max, grid_band_power, grid_freq, grid_sample, slope_curve, GRID_N};
use crate::settings::{BarBands, ChannelMode, Curve, FreqScale, SpectrumSettings, SpectrumStyle};
use crate::util::{fmt_freq, fmt_freq_precise, note_name, FreqAxis, SILENCE_DB};
use egui::{pos2, vec2, Align2, Color32, Id, Mesh, Painter, Pos2, Rect, Response, Shape, Ui};
use std::sync::atomic::Ordering;

const HOVER_FREQ: &str = "mb-spectrum-hover-freq";

struct Columns {
    xs: Vec<f32>,
    lo: Vec<f32>,
    hi: Vec<f32>,
}

impl Columns {
    fn new(plot: Rect, axis: &FreqAxis) -> Self {
        let n = (plot.width().max(2.0)) as usize;
        let w = plot.width().max(1.0);
        let mut c = Columns { xs: Vec::with_capacity(n + 1), lo: Vec::with_capacity(n + 1), hi: Vec::with_capacity(n + 1) };
        for i in 0..=n {
            let x = plot.left() + i as f32;
            c.xs.push(x);
            c.lo.push(axis.from_t(((i as f32 - 0.5) / w).max(0.0)));
            c.hi.push(axis.from_t(((i as f32 + 0.5) / w).min(1.0)));
        }
        c
    }

    fn values(&self, curve: &[f32]) -> Vec<f32> {
        (0..self.xs.len()).map(|i| grid_band_max(curve, self.lo[i], self.hi[i])).collect()
    }
}

fn points(cols: &Columns, vals: &[f32], plot: Rect, min: f32, max: f32) -> Vec<Pos2> {
    cols.xs.iter().zip(vals).map(|(&x, &v)| pos2(x, draw::db_to_y(v, min, max, plot))).collect()
}

/// ISO / fractional-octave band centers and edges.
pub fn bands(kind: BarBands, min: f32, max: f32) -> Vec<(f32, f32, f32)> {
    let mut v = Vec::new();
    match kind {
        BarBands::Semitone => {
            for n in 12..=135 {
                let f = 440.0 * 2f32.powf((n as f32 - 69.0) / 12.0);
                let k = 2f32.powf(1.0 / 24.0);
                if f / k >= min && f * k <= max {
                    v.push((f, f / k, f * k));
                }
            }
        }
        _ => {
            let div = match kind {
                BarBands::Octave => 1.0,
                BarBands::Third => 3.0,
                BarBands::Sixth => 6.0,
                _ => 12.0,
            };
            let k = 2f32.powf(0.5 / div);
            for i in -60..=60 {
                let f = 1000.0 * 2f32.powf(i as f32 / div);
                if f / k >= min * 0.999 && f * k <= max * 1.001 {
                    v.push((f, f / k, f * k));
                }
            }
        }
    }
    v
}

/// Mean offset between a curve and a reference over the musically relevant range.
fn align_offset(curve: &[f32], reference: &[f32]) -> f32 {
    let (mut sum, mut n) = (0.0, 0);
    for i in 0..GRID_N.min(curve.len()).min(reference.len()) {
        let f = grid_freq(i as f32);
        if (60.0..=10_000.0).contains(&f) && curve[i] > SILENCE_DB + 1.0 {
            sum += curve[i] - reference[i];
            n += 1;
        }
    }
    if n > 0 {
        sum / n as f32
    } else {
        0.0
    }
}

fn sloped(c: &Curve, slope: &[f32]) -> Vec<f32> {
    c.db.iter().zip(slope).map(|(d, s)| d + s).collect()
}

fn draw_curve(p: &Painter, pal: &Pal, s: &SpectrumSettings, cols: &Columns, vals: &[f32], plot: Rect, color: Color32, fill: bool) {
    let pts = points(cols, vals, plot, s.min_db, s.max_db);
    match s.style {
        SpectrumStyle::ColorMapped => {
            let map = &s.color_map;
            let range = (s.max_db - s.min_db).max(1.0);
            let colored: Vec<(Pos2, Color32)> = pts.iter().zip(vals).map(|(pt, v)| (*pt, map.eval((v - s.min_db) / range))).collect();
            if fill {
                p.add(draw::fill_under_colored(&colored, plot.bottom(), with_alpha(map.eval(0.0), 0.0)));
            }
            draw::trace(p, pal, pts, pal.line, with_alpha(map.eval(1.0), 0.9));
        }
        _ => {
            if fill && s.style == SpectrumStyle::Filled {
                p.add(draw::fill_under(&pts, plot.bottom(), with_alpha(color, s.fill_alpha), with_alpha(color, 0.02)));
            }
            draw::trace(p, pal, pts, pal.line, color);
        }
    }
}

fn draw_bars(p: &Painter, pal: &Pal, s: &SpectrumSettings, axis: &FreqAxis, plot: Rect, curve: &CurveState, color: Color32) {
    let range = (s.max_db - s.min_db).max(1.0);
    let seg = 4.0;
    for (_, lo, hi) in bands(s.bar_bands, axis.min, axis.max) {
        let x0 = plot.left() + axis.to_t(lo) * plot.width() + 1.0;
        let x1 = plot.left() + axis.to_t(hi) * plot.width() - 1.0;
        if x1 - x0 < 1.0 {
            continue;
        }
        let v = grid_band_power(&curve.live, lo, hi);
        let top = draw::db_to_y(v, s.min_db, s.max_db, plot);
        let mut mesh = Mesh::default();
        let mut y = plot.bottom();
        while y - seg > top - 0.5 {
            let t = ((y_to_db(y - seg, s, plot) - s.min_db) / range).clamp(0.0, 1.0);
            let c = if s.color_map.name == "Classic" { level_gradient(pal, t, color) } else { s.color_map.eval(t) };
            draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x0, y - seg + 1.0), pos2(x1, y)), c);
            y -= seg;
        }
        p.add(mesh);
        if s.peak_hold && curve.peak.len() == GRID_N {
            let pv = grid_band_power(&curve.peak, lo, hi);
            let py = draw::db_to_y(pv, s.min_db, s.max_db, plot);
            p.line_segment([pos2(x0, py), pos2(x1, py)], stroke(2.0, with_alpha(pal.text, 0.8)));
        }
    }
}

fn y_to_db(y: f32, s: &SpectrumSettings, plot: Rect) -> f32 {
    draw::y_to_db(y, s.min_db, s.max_db, plot)
}

fn level_gradient(pal: &Pal, t: f32, base: Color32) -> Color32 {
    if t > 0.9 {
        pal.bad
    } else if t > 0.75 {
        draw::mix(base, pal.warn, (t - 0.75) / 0.15)
    } else {
        draw::mix(draw::scale_color(base, 0.55), base, t / 0.75)
    }
}

fn draw_piano(p: &Painter, pal: &Pal, axis: &FreqAxis, r: Rect, highlight: Option<i32>) {
    p.rect_filled(r, 0.0, pal.well(0.3));
    let k = 2f32.powf(1.0 / 24.0);
    for black in [false, true] {
        for n in 12..=131 {
            let is_black = matches!(n % 12, 1 | 3 | 6 | 8 | 10);
            if is_black != black {
                continue;
            }
            let f = 440.0 * 2f32.powf((n as f32 - 69.0) / 12.0);
            if f < axis.min || f > axis.max {
                continue;
            }
            let x0 = r.left() + axis.to_t(f / k) * r.width();
            let x1 = r.left() + axis.to_t(f * k) * r.width();
            let lit = highlight == Some(n);
            let c = if lit {
                pal.primary
            } else if is_black {
                Color32::from_gray(25)
            } else {
                draw::scale_color(Color32::from_gray(200), pal.brightness)
            };
            let kr = if is_black {
                Rect::from_min_max(pos2(x0, r.top()), pos2(x1.max(x0 + 1.0), r.top() + r.height() * 0.62))
            } else {
                Rect::from_min_max(pos2(x0 + 0.5, r.top()), pos2((x1 - 0.5).max(x0 + 1.0), r.bottom()))
            };
            p.rect_filled(kr, 0.0, c);
            if n % 12 == 0 && !black && x1 - x0 > 3.0 {
                draw::small(p, pos2(x0 + 1.0, r.bottom()), Align2::LEFT_BOTTOM, format!("C{}", n / 12 - 1), Color32::from_gray(60));
            }
        }
    }
}

fn draw_radial(p: &Painter, pal: &Pal, s: &SpectrumSettings, axis: &FreqAxis, rect: Rect, curve: &[f32], peak: &[f32]) {
    let c = rect.center();
    let big_r = (rect.width().min(rect.height()) * 0.5 - 14.0).max(10.0);
    let r0 = big_r * 0.18;
    let range = (s.max_db - s.min_db).max(1.0);
    for k in 1..=4 {
        let rr = r0 + (big_r - r0) * k as f32 / 4.0;
        p.circle_stroke(c, rr, stroke(1.0, pal.grid));
    }
    let n = 360;
    let pt = |i: usize, v: f32| {
        let t = i as f32 / n as f32;
        let a = -std::f32::consts::FRAC_PI_2 + t * std::f32::consts::TAU;
        let rr = r0 + (big_r - r0) * ((v - s.min_db) / range).clamp(0.0, 1.0);
        c + vec2(a.cos(), a.sin()) * rr
    };
    let vals: Vec<f32> = (0..=n)
        .map(|i| {
            let t0 = (i as f32 - 0.5) / n as f32;
            let t1 = (i as f32 + 0.5) / n as f32;
            grid_band_max(curve, axis.from_t(t0.max(0.0)), axis.from_t(t1.min(1.0)))
        })
        .collect();
    let mut mesh = Mesh::default();
    mesh.colored_vertex(c, with_alpha(s.color_map.eval(0.0), 0.0));
    for (i, &v) in vals.iter().enumerate() {
        mesh.colored_vertex(pt(i, v), with_alpha(s.color_map.eval((v - s.min_db) / range), 0.85));
        if i > 0 {
            mesh.add_triangle(0, i as u32, i as u32 + 1);
        }
    }
    p.add(mesh);
    let outline: Vec<Pos2> = vals.iter().enumerate().map(|(i, &v)| pt(i, v)).collect();
    draw::trace(p, pal, outline, pal.line, pal.primary);
    if s.peak_hold && peak.len() == GRID_N {
        let pk: Vec<Pos2> = (0..=n).map(|i| pt(i, grid_sample(peak, axis.from_t(i as f32 / n as f32)))).collect();
        p.add(Shape::line(pk, stroke(1.0, with_alpha(pal.text, 0.4))));
    }
    for (f, major) in axis.ticks() {
        if !major {
            continue;
        }
        let t = axis.to_t(f);
        let a = -std::f32::consts::FRAC_PI_2 + t * std::f32::consts::TAU;
        let dir = vec2(a.cos(), a.sin());
        p.line_segment([c + dir * r0, c + dir * big_r], stroke(1.0, pal.grid));
        draw::small(p, c + dir * (big_r + 8.0), Align2::CENTER_CENTER, fmt_freq(f), pal.dim);
    }
}

pub fn draw(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.spectrum;
    let an = &mc.an.spectrum;
    let p = ui.painter_at(rect);
    let sr = an.sample_rate;
    let smooth = if s.smoothing > 0.0 { format!("  ·  1/{:.0} oct", 1.0 / s.smoothing) } else { String::new() };
    draw::title(
        &p,
        rect,
        pal,
        &format!(
            "SPECTRUM  ·  {}  ·  FFT {}{}  ·  {:+.1} dB/oct{}",
            s.channels.label(),
            an.fft_size(),
            if s.multi_resolution { " MR" } else { "" },
            s.slope,
            smooth
        ),
    );
    let axis = FreqAxis::new(s.freq_scale, s.min_freq, s.max_freq.min(sr * 0.5));
    let piano_h = if s.piano { 16.0 } else { 0.0 };
    let plot = Rect::from_min_max(rect.min + vec2(32.0, 22.0), rect.max - vec2(8.0, 16.0 + piano_h));
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let slope = slope_curve(s.slope);

    if s.style == SpectrumStyle::Radial {
        if let Some(c) = an.curves.first() {
            draw_radial(&p, pal, s, &axis, plot, &c.live, &c.peak);
        }
        return;
    }

    let mirrored = s.style == SpectrumStyle::Mirrored;
    let (plot_a, plot_b) = if mirrored {
        let h = plot.height() / 2.0;
        (Rect::from_min_max(plot.min, pos2(plot.right(), plot.top() + h)), Rect::from_min_max(pos2(plot.left(), plot.top() + h), plot.max))
    } else {
        (plot, plot)
    };
    // The mirrored lower half is drawn upside down by flipping its dB range.
    let flip = |r: Rect| Rect::from_min_max(pos2(r.left(), r.bottom()), pos2(r.right(), r.top()));

    draw::db_grid(&p, pal, plot_a, s.min_db, s.max_db, true);
    if mirrored {
        let pb = flip(plot_b);
        let step = crate::util::nice_step((s.max_db - s.min_db) / (plot_b.height() / 28.0).max(1.0)).max(1.0);
        let mut d = (s.min_db / step).ceil() * step;
        while d <= s.max_db {
            let y = draw::db_to_y(d, s.min_db, s.max_db, pb);
            p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], stroke(1.0, pal.grid));
            d += step;
        }
    }
    draw::freq_grid_x(&p, pal, plot, &axis, true);
    for &f in &s.ref_lines {
        if f >= axis.min && f <= axis.max {
            let x = plot.left() + axis.to_t(f) * plot.width();
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, with_alpha(pal.warn, 0.6)));
            draw::small(&p, pos2(x + 2.0, plot.top() + 2.0), Align2::LEFT_TOP, fmt_freq(f), with_alpha(pal.warn, 0.8));
        }
    }

    let cols = Columns::new(plot, &axis);

    // Threshold highlight area.
    if s.threshold_enabled {
        let y = draw::db_to_y(s.threshold_db, s.min_db, s.max_db, plot_a);
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], stroke(1.0, with_alpha(pal.warn, 0.7)));
        draw::small(&p, pos2(plot.right() - 2.0, y - 1.0), Align2::RIGHT_BOTTOM, format!("{:.0} dB", s.threshold_db), pal.warn);
    }

    // Masking: where this signal and the reference are both present at similar levels.
    let masking_ref = an.sidechain.as_ref().map(|c| &c.live).or_else(|| an.peers.first().map(|o| &o.state.live));
    let main_vals = an.curves.first().map(|c| cols.values(&c.live));
    if s.masking {
        if let (Some(other), Some(main)) = (masking_ref, &main_vals) {
            let ov = cols.values(other);
            let floor = s.min_db + (s.max_db - s.min_db) * 0.3;
            let mut mesh = Mesh::default();
            for i in 0..cols.xs.len().saturating_sub(1) {
                let (a, b) = (main[i], ov[i]);
                let d = (a - b).abs();
                if a > floor && b > floor && d < s.masking_range_db {
                    let k = (1.0 - d / s.masking_range_db.max(0.1)) * 0.45;
                    let top = draw::db_to_y(a.max(b), s.min_db, s.max_db, plot_a);
                    draw::add_rect(
                        &mut mesh,
                        Rect::from_min_max(pos2(cols.xs[i], top), pos2(cols.xs[i + 1], plot_a.bottom())),
                        with_alpha(pal.bad, k),
                    );
                }
            }
            p.add(mesh);
        }
    }

    // Peers and sidechain.
    for o in &an.peers {
        if o.state.live.len() == GRID_N {
            let v = cols.values(&o.state.live);
            let pts = points(&cols, &v, plot_a, s.min_db, s.max_db);
            p.add(draw::fill_under(&pts, plot_a.bottom(), with_alpha(o.color, 0.10), with_alpha(o.color, 0.0)));
            draw::trace(&p, pal, pts, pal.line, with_alpha(o.color, 0.85));
        }
    }
    if let Some(sc) = &an.sidechain {
        if sc.live.len() == GRID_N {
            let v = cols.values(&sc.live);
            let pts = points(&cols, &v, plot_a, s.min_db, s.max_db);
            p.add(draw::fill_under(&pts, plot_a.bottom(), with_alpha(pal.tertiary, 0.12), with_alpha(pal.tertiary, 0.0)));
            draw::trace(&p, pal, pts, pal.line, with_alpha(pal.tertiary, 0.9));
        }
    }
    if s.width_overlay && an.side.live.len() == GRID_N {
        let v = cols.values(&an.side.live);
        let pts = points(&cols, &v, plot_a, s.min_db, s.max_db);
        p.add(Shape::line(pts, stroke(1.0, with_alpha(pal.tertiary, 0.7))));
    }

    // Snapshots and target.
    for snap in s.snapshots.iter().filter(|c| c.visible && c.db.len() == GRID_N) {
        let v = cols.values(&sloped(snap, &slope));
        draw::dashed(&p, &points(&cols, &v, plot_a, s.min_db, s.max_db), 1.2, snap.color, 6.0);
    }
    let mut target_aligned: Option<Vec<f32>> = None;
    if let (Some(t), true) = (&s.target, s.show_target) {
        if t.db.len() == GRID_N {
            let ts = sloped(t, &slope);
            let reference = an.curves.first().map(|c| if s.average && c.average.len() == GRID_N { &c.average } else { &c.live });
            let off = s.target_offset_db + if s.target_align { reference.map(|r| align_offset(r, &ts)).unwrap_or(0.0) } else { 0.0 };
            let ta: Vec<f32> = ts.iter().map(|d| d + off).collect();
            let v = cols.values(&ta);
            draw::dashed(&p, &points(&cols, &v, plot_a, s.min_db, s.max_db), 1.6, t.color, 8.0);
            draw::small(&p, pos2(plot.right() - 4.0, plot.top() + 2.0), Align2::RIGHT_TOP, format!("target: {}", t.name), t.color);
            target_aligned = Some(ta);
        }
    }

    // Main curves.
    let nsig = an.curves.len();
    for (ci, c) in an.curves.iter().enumerate() {
        if c.live.len() != GRID_N {
            continue;
        }
        let sig = an.signals().get(ci).copied().unwrap_or(crate::settings::Signal::Mid);
        let color = pal.signal_color(sig);
        let target_rect = if mirrored && ci == 1 { flip(plot_b) } else { plot_a };
        if mirrored && nsig == 1 {
            // Single signal: mirror the same curve.
            let v = cols.values(&c.live);
            draw_curve(&p, pal, s, &cols, &v, plot_a, color, true);
            draw_curve(&p, pal, s, &cols, &v, flip(plot_b), color, true);
        } else if s.style == SpectrumStyle::Bars {
            draw_bars(&p, pal, s, &axis, target_rect, c, color);
        } else {
            let v = cols.values(&c.live);
            draw_curve(&p, pal, s, &cols, &v, target_rect, color, ci == 0 || mirrored);
        }
        if s.average && c.average.len() == GRID_N {
            let v = cols.values(&c.average);
            draw::dashed(&p, &points(&cols, &v, target_rect, s.min_db, s.max_db), 1.4, draw::mix(color, Color32::WHITE, 0.4), 5.0);
        }
        if s.peak_hold && s.style != SpectrumStyle::Bars && c.peak.len() == GRID_N {
            let v = cols.values(&c.peak);
            p.add(Shape::line(points(&cols, &v, target_rect, s.min_db, s.max_db), stroke(1.0, with_alpha(color, 0.35))));
        }
        if s.threshold_enabled && ci == 0 && !mirrored {
            let v = cols.values(&c.live);
            let ty = draw::db_to_y(s.threshold_db, s.min_db, s.max_db, plot_a);
            let mut mesh = Mesh::default();
            for i in 0..v.len().saturating_sub(1) {
                if v[i] > s.threshold_db {
                    let y = draw::db_to_y(v[i], s.min_db, s.max_db, plot_a);
                    draw::add_rect(
                        &mut mesh,
                        Rect::from_min_max(pos2(cols.xs[i], y), pos2(cols.xs[i + 1], ty)),
                        with_alpha(pal.warn, 0.45),
                    );
                }
            }
            p.add(mesh);
        }
    }

    // Difference to target, drawn around the center line (+-12 dB over the plot height).
    if s.target_difference {
        if let (Some(ta), Some(c)) = (&target_aligned, an.curves.first()) {
            let reference = if s.average && c.average.len() == GRID_N { &c.average } else { &c.live };
            let diff: Vec<f32> = reference.iter().zip(ta).map(|(a, b)| a - b).collect();
            let mid = plot.center().y;
            let scale = plot.height() / 2.0 / 12.0;
            p.line_segment([pos2(plot.left(), mid), pos2(plot.right(), mid)], stroke(1.0, with_alpha(pal.text, 0.25)));
            let pts: Vec<Pos2> = cols
                .xs
                .iter()
                .enumerate()
                .map(|(i, &x)| {
                    let f = (cols.lo[i] * cols.hi[i]).sqrt();
                    pos2(x, (mid - grid_sample(&diff, f).clamp(-12.0, 12.0) * scale).clamp(plot.top(), plot.bottom()))
                })
                .collect();
            p.add(Shape::line(pts, stroke(1.5, pal.warn)));
            draw::small(&p, pos2(plot.left() + 4.0, plot.top() + 2.0), Align2::LEFT_TOP, "difference to target (±12 dB)", pal.warn);
        }
    }

    // Peak readout.
    let peak = an.top_peak(axis.min, axis.max);
    if s.peak_readout {
        if let Some((f, db)) = peak {
            if db > s.min_db + 6.0 {
                let x = plot.left() + axis.to_t(f) * plot.width();
                let y = draw::db_to_y(db, s.min_db, s.max_db, plot_a);
                p.circle_filled(pos2(x, y), 2.5, pal.text);
                let label = format!("{}  {}  {:.1}", fmt_freq(f), note_name(f, 440.0), db);
                let anchor = if x > plot.right() - 120.0 { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
                let off = if anchor == Align2::RIGHT_BOTTOM { vec2(-5.0, -4.0) } else { vec2(5.0, -4.0) };
                draw::mono(&p, pos2(x, y) + off, anchor, label, 10.0, pal.text);
            }
        }
    }

    if s.piano {
        let pr = Rect::from_min_max(pos2(plot.left(), plot.bottom() + 1.0), pos2(plot.right(), plot.bottom() + piano_h));
        let lit = peak.filter(|p| p.1 > s.min_db + 12.0).map(|(f, _)| crate::util::freq_to_midi(f, 440.0).round() as i32);
        draw_piano(&p, pal, &axis, pr, lit);
    }

    // Legends for overlays.
    let mut ly = plot.top() + 14.0;
    if an.sidechain.is_some() {
        draw::small(&p, pos2(plot.right() - 4.0, ly), Align2::RIGHT_TOP, "sidechain", pal.tertiary);
        ly += 12.0;
    }
    for o in &an.peers {
        draw::small(&p, pos2(plot.right() - 4.0, ly), Align2::RIGHT_TOP, &o.name, o.color);
        ly += 12.0;
    }

    // Band audition (Alt+drag, plugin only).
    let alt = ui.input(|i| i.modifiers.alt);
    let mon = &mc.src.monitor;
    if mc.env.can_monitor {
        if resp.dragged() && (alt || mc.st.audition) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let f = axis.from_t(((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0));
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0.0 {
                    let q = (mon.audition_q.load(Ordering::Relaxed) * (1.0 + scroll * 0.004)).clamp(0.5, 30.0);
                    mon.audition_q.store(q, Ordering::Relaxed);
                }
                mon.audition_freq.store(f, Ordering::Relaxed);
                mon.audition.store(true, Ordering::Relaxed);
                mc.st.audition = true;
            }
        } else if mc.st.audition && !resp.dragged() {
            mon.audition.store(false, Ordering::Relaxed);
            mc.st.audition = false;
        }
        if mon.audition.load(Ordering::Relaxed) {
            let f = mon.audition_freq.load(Ordering::Relaxed);
            let q = mon.audition_q.load(Ordering::Relaxed);
            let bw = 2.0 / std::f32::consts::LN_2 * (1.0 / (2.0 * q)).asinh();
            let k = 2f32.powf(bw / 2.0);
            let x0 = plot.left() + axis.to_t(f / k).clamp(0.0, 1.0) * plot.width();
            let x1 = plot.left() + axis.to_t(f * k).clamp(0.0, 1.0) * plot.width();
            p.rect_filled(Rect::from_min_max(pos2(x0, plot.top()), pos2(x1, plot.bottom())), 0.0, with_alpha(pal.primary, 0.18));
            let x = plot.left() + axis.to_t(f) * plot.width();
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.5, pal.primary));
            draw::badge(
                &p,
                pos2(x, plot.top() + 4.0),
                Align2::CENTER_TOP,
                &format!("listening {}  Q {:.1}", fmt_freq_precise(f), q),
                pal.primary,
                Color32::BLACK,
            );
        }
    }

    // Hover readout.
    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) {
                let f = axis.from_t((pos.x - plot.left()) / plot.width());
                ui.ctx().data_mut(|d| d.insert_temp(Id::new(HOVER_FREQ), f));
                p.line_segment([pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())], stroke(1.0, with_alpha(pal.text, 0.25)));
                p.line_segment([pos2(plot.left(), pos.y), pos2(plot.right(), pos.y)], stroke(1.0, with_alpha(pal.text, 0.15)));
                let mut text = format!("{}  {}", fmt_freq_precise(f), note_name(f, 440.0));
                let in_b = mirrored && pos.y > plot_b.top();
                let cursor_db = if in_b {
                    draw::y_to_db(pos.y, s.min_db, s.max_db, flip(plot_b))
                } else {
                    draw::y_to_db(pos.y, s.min_db, s.max_db, plot_a)
                };
                text += &format!("\ncursor {:.1} dB", cursor_db);
                for (ci, c) in an.curves.iter().enumerate() {
                    if c.live.len() == GRID_N {
                        let sig = an.signals().get(ci).map(|s| s.label()).unwrap_or("");
                        text += &format!("\n{sig:<6} {:.1} dB", grid_sample(&c.live, f));
                        if s.peak_hold {
                            text += &format!("  (peak {:.1})", grid_sample(&c.peak, f));
                        }
                    }
                }
                if let Some(sc) = &an.sidechain {
                    text += &format!("\nsidech {:.1} dB", grid_sample(&sc.live, f));
                }
                for o in &an.peers {
                    text += &format!("\n{} {:.1} dB", o.name, grid_sample(&o.state.live, f));
                }
                if mc.env.can_monitor {
                    text += "\nAlt+drag to listen to this band";
                }
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let hover_f: Option<f32> = ui.ctx().data(|d| d.get_temp(Id::new(HOVER_FREQ)));
    let an = &mut mc.an.spectrum;
    let s = &mut mc.s.spectrum;
    ui.menu_button("Style", |ui| {
        for &st in SpectrumStyle::ALL {
            ui.radio_value(&mut s.style, st, st.label());
        }
        if s.style == SpectrumStyle::Bars {
            ui.separator();
            for &b in BarBands::ALL {
                ui.radio_value(&mut s.bar_bands, b, b.label());
            }
        }
    });
    ui.menu_button("Channels", |ui| {
        for &c in ChannelMode::ALL {
            ui.radio_value(&mut s.channels, c, c.label());
        }
    });
    ui.menu_button("Resolution", |ui| {
        for size in [1024usize, 2048, 4096, 8192, 16384, 32768, 65536] {
            ui.radio_value(&mut s.fft_size, size, format!("FFT {size}"));
        }
        ui.checkbox(&mut s.multi_resolution, "Multi-resolution (faster highs)");
    });
    ui.menu_button("Slope", |ui| {
        for v in [0.0f32, 3.0, 4.5, 6.0] {
            ui.radio_value(&mut s.slope, v, format!("{v:.1} dB/oct"));
        }
    });
    ui.menu_button("Smoothing", |ui| {
        for (v, l) in [
            (0.0f32, "Off"),
            (1.0 / 24.0, "1/24 octave"),
            (1.0 / 12.0, "1/12 octave"),
            (1.0 / 6.0, "1/6 octave"),
            (1.0 / 3.0, "1/3 octave"),
            (1.0, "1 octave"),
        ] {
            ui.radio_value(&mut s.smoothing, v, l);
        }
    });
    ui.menu_button("Frequency scale", |ui| {
        for &f in FreqScale::ALL {
            ui.radio_value(&mut s.freq_scale, f, f.label());
        }
    });
    ui.separator();
    ui.checkbox(&mut s.peak_hold, "Peak hold");
    ui.checkbox(&mut s.average, "Long-term average");
    ui.checkbox(&mut s.peak_readout, "Peak frequency readout");
    ui.checkbox(&mut s.piano, "Piano keyboard");
    ui.checkbox(&mut s.width_overlay, "Side (width) overlay");
    ui.checkbox(&mut s.masking, "Masking highlight (sidechain / instance)");
    ui.checkbox(&mut s.threshold_enabled, "Threshold highlight");
    ui.separator();
    if ui.button("Reset peaks").clicked() {
        an.reset_peaks();
        ui.close_menu();
    }
    if ui.button("Reset average").clicked() {
        an.reset_average();
        ui.close_menu();
    }
    let slope = slope_curve(s.slope);
    let unslope = |c: &[f32]| -> Vec<f32> { c.iter().zip(&slope).map(|(a, b)| a - b).collect() };
    if let Some(c) = an.curves.first() {
        if c.live.len() == GRID_N && ui.button("Capture snapshot").clicked() {
            mc.st.snapshot_count += 1;
            let colors = [mc.pal.warn, mc.pal.good, mc.pal.bad, mc.pal.tertiary, mc.pal.secondary];
            let src = if s.average && c.average.len() == GRID_N { &c.average } else { &c.live };
            s.snapshots.push(Curve {
                name: format!("Snapshot {}", mc.st.snapshot_count),
                db: unslope(src),
                visible: true,
                color: colors[mc.st.snapshot_count % colors.len()],
            });
            ui.close_menu();
        }
        let src = if s.average && c.average.len() == GRID_N {
            Some(&c.average)
        } else if c.live.len() == GRID_N {
            Some(&c.live)
        } else {
            None
        };
        if let Some(src) = src {
            if ui.button(if s.average { "Use average as target" } else { "Use current spectrum as target" }).clicked() {
                s.target = Some(Curve { name: "Captured".into(), db: unslope(src), visible: true, color: mc.pal.warn });
                s.show_target = true;
                ui.close_menu();
            }
        }
    }
    if ui.button("Load target from audio file...").clicked() {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Audio", &["wav", "flac", "mp3", "ogg", "aif", "aiff", "m4a", "aac", "caf", "mkv"])
            .pick_file()
        {
            mc.st.offline = Some(crate::tools::offline::Job::start_as_target(path));
            mc.st.toast("Analyzing reference... it becomes the target when done");
        }
        ui.close_menu();
    }
    if s.target.is_some() {
        ui.checkbox(&mut s.show_target, "Show target");
        ui.checkbox(&mut s.target_difference, "Show difference to target");
        if ui.button("Clear target").clicked() {
            s.target = None;
            ui.close_menu();
        }
    }
    if !s.snapshots.is_empty() && ui.button("Clear snapshots").clicked() {
        s.snapshots.clear();
        ui.close_menu();
    }
    if let Some(f) = hover_f {
        if ui.button(format!("Add reference line at {}", fmt_freq_precise(f))).clicked() {
            s.ref_lines.push((f * 10.0).round() / 10.0);
            ui.close_menu();
        }
    }
    if !s.ref_lines.is_empty() && ui.button("Clear reference lines").clicked() {
        s.ref_lines.clear();
        ui.close_menu();
    }
}
