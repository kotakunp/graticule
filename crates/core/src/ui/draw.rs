//! Drawing helpers shared by every module.

use super::style;
use crate::theme::{Backdrop, FontChoice, Look, MeterStyle, PanelStyle, Theme, TitleCase, TitleStyle};
use crate::util::{fmt_freq, nice_step, FreqAxis};
use egui::{pos2, vec2, Align2, Color32, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// Theme colors with the global brightness (dim) applied.
#[derive(Clone)]
pub struct Pal {
    pub bg: Color32,
    pub panel: Color32,
    pub border: Color32,
    pub grid: Color32,
    pub grid_strong: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub primary: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub low: Color32,
    pub mid: Color32,
    pub high: Color32,
    pub rounding: f32,
    pub line: f32,
    pub borders: bool,
    pub brightness: f32,
    pub light: bool,
    pub look: Look,
    /// `look.glow`, clamped to 0..1.
    pub glow: f32,
    /// The look's named font families are installed (false on the very first frame).
    pub fonts: bool,
    /// Seconds, for subtle motion.
    pub time: f32,
}

pub fn scale_color(c: Color32, k: f32) -> Color32 {
    let f = |x: u8| (x as f32 * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

impl Pal {
    pub fn new(t: &Theme) -> Self {
        let k = t.brightness.clamp(0.1, 1.0);
        let d = |c: Color32| scale_color(c, k);
        let lum = |c: Color32| 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
        let go = t.look.grid_opacity.clamp(0.0, 1.0);
        Self {
            bg: d(t.background),
            panel: d(t.panel),
            border: d(t.border),
            grid: mix(d(t.panel), d(t.grid), go),
            grid_strong: mix(d(t.panel), d(t.grid_strong), go),
            text: d(t.text),
            dim: d(t.text_dim),
            primary: d(t.primary),
            secondary: d(t.secondary),
            tertiary: d(t.tertiary),
            good: d(t.good),
            warn: d(t.warn),
            bad: d(t.bad),
            low: d(t.band_low),
            mid: d(t.band_mid),
            high: d(t.band_high),
            rounding: t.rounding,
            line: t.line_width.max(0.5),
            borders: t.show_borders,
            brightness: k,
            light: lum(t.background) > 128.0,
            look: t.look,
            glow: t.look.glow.clamp(0.0, 1.0),
            fonts: false,
            time: 0.0,
        }
    }

    /// Tints the window background and panels for the standalone app's opacity setting without
    /// touching the persisted theme.
    pub fn with_background_alpha(mut self, alpha: f32) -> Self {
        if alpha < 0.999 {
            self.bg = with_alpha(self.bg, alpha);
            self.panel = with_alpha(self.panel, alpha.max(0.35));
        }
        self
    }

    pub fn signal_color(&self, sig: crate::settings::Signal) -> Color32 {
        use crate::settings::Signal;
        match sig {
            Signal::Mid | Signal::Left => self.primary,
            Signal::Right => self.secondary,
            Signal::Side => self.tertiary,
        }
    }

    /// Color for a meter level relative to the top of the scale.
    pub fn level_color(&self, db: f32, warn_at: f32, bad_at: f32) -> Color32 {
        if db >= bad_at {
            self.bad
        } else if db >= warn_at {
            self.warn
        } else {
            self.good
        }
    }

    /// Recessed background for meters and strips (darker on dark themes, a light tint on paper).
    pub fn well(&self, depth: f32) -> Color32 {
        if self.light {
            shade(self.panel, -depth * 0.2)
        } else {
            mix(self.panel, Color32::BLACK, depth)
        }
    }

    pub fn tooltip_bg(&self) -> Color32 {
        if self.light {
            Color32::from_rgba_unmultiplied(255, 255, 255, 240)
        } else {
            Color32::from_rgba_unmultiplied(8, 9, 12, 235)
        }
    }
}

#[inline]
pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

/// Multiplies a color's opacity (unlike [`with_alpha`], which replaces it).
pub fn fade(c: Color32, k: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a as f32 * k.clamp(0.0, 1.0)).round() as u8)
}

/// Moves a color toward white (t > 0) or black (t < 0), keeping its opacity.
pub fn shade(c: Color32, t: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let f = |x: u8| {
        let x = x as f32;
        (if t >= 0.0 { x + (255.0 - x) * t } else { x * (1.0 + t) }).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(f(r), f(g), f(b), a)
}

pub fn font_display(pal: &Pal, size: f32) -> FontId {
    if pal.fonts {
        FontId::new(size, FontFamily::Name(style::DISPLAY.into()))
    } else {
        FontId::proportional(size)
    }
}

pub fn font_numerals(pal: &Pal, size: f32) -> FontId {
    if pal.fonts {
        FontId::new(size, FontFamily::Name(style::NUMERALS.into()))
    } else {
        FontId::monospace(size)
    }
}

/// Font for big glyphs that are not only digits (the tuner's note name).
pub fn font_hero(pal: &Pal, size: f32) -> FontId {
    // Seven-segment and the stock monospace font can't do letters justice.
    if matches!(pal.look.number_font, FontChoice::Default | FontChoice::Dseg7) {
        font_display(pal, size)
    } else {
        font_numerals(pal, size)
    }
}

/// A signal trace, with bloom when the look glows.
pub fn trace(p: &Painter, pal: &Pal, pts: Vec<Pos2>, width: f32, color: Color32) {
    if pts.len() < 2 {
        return;
    }
    if pal.glow > 0.01 && !pal.light {
        let g = pal.glow;
        p.add(Shape::line(pts.clone(), stroke(width * 4.0 + 2.0, fade(color, 0.05 * g))));
        p.add(Shape::line(pts.clone(), stroke(width * 2.0 + 0.5, fade(color, 0.15 * g))));
    }
    let core = if pal.look.hot_core { shade(color, 0.3) } else { color };
    p.add(Shape::line(pts, stroke(width, core)));
}

/// Vertical gradient over a rectangle.
pub fn vgrad(p: &Painter, r: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(r.left_top(), top);
    m.colored_vertex(r.right_top(), top);
    m.colored_vertex(r.right_bottom(), bottom);
    m.colored_vertex(r.left_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(m);
}

/// Horizontal gradient that peaks in the middle (a light catching an edge).
fn edge_light(p: &Painter, r: Rect, c: Color32) {
    let mut m = Mesh::default();
    let mid = r.center().x;
    let clear = fade(c, 0.0);
    for (x, col) in [(r.left(), clear), (mid, c), (r.right(), clear)] {
        m.colored_vertex(pos2(x, r.top()), col);
        m.colored_vertex(pos2(x, r.bottom()), col);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    m.add_triangle(2, 3, 4);
    m.add_triangle(3, 5, 4);
    p.add(m);
}

/// Elliptical glow fading to transparent.
pub fn radial(p: &Painter, center: Pos2, radius: Vec2, inner: Color32, outer: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(center, inner);
    let n = 48;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        m.colored_vertex(center + vec2(a.cos() * radius.x, a.sin() * radius.y), outer);
        if i > 0 {
            m.add_triangle(0, i, i + 1);
        }
    }
    p.add(m);
}

/// Faint horizontal brush marks (metal panels).
fn brushed(p: &Painter, r: Rect, strength: f32) {
    let mut m = Mesh::default();
    let mut y = r.top();
    let mut i = 0u32;
    while y < r.bottom() {
        let h = (i.wrapping_mul(2654435761) >> 7) % 100;
        let a = 0.012 + h as f32 / 100.0 * 0.03;
        let c = if h.is_multiple_of(3) {
            Color32::from_black_alpha((a * 255.0 * strength) as u8)
        } else {
            Color32::from_white_alpha((a * 120.0 * strength) as u8)
        };
        add_rect(&mut m, Rect::from_min_max(pos2(r.left(), y), pos2(r.right(), (y + 1.0).min(r.bottom()))), c);
        y += 1.0 + (h % 2) as f32;
        i += 1;
    }
    p.add(m);
}

fn screw(p: &Painter, c: Pos2, r: f32, base: Color32, angle: f32) {
    p.circle_filled(c + vec2(0.0, 0.6), r + 0.6, Color32::from_black_alpha(110));
    p.circle_filled(c, r, shade(base, 0.25));
    p.circle_stroke(c, r, stroke(0.8, shade(base, -0.45)));
    let d = vec2(angle.cos(), angle.sin()) * (r * 0.7);
    p.line_segment([c - d, c + d], stroke(1.0, shade(base, -0.55)));
}

/// Window background (behind every panel).
pub fn background(p: &Painter, r: Rect, pal: &Pal) {
    p.rect_filled(r, 0.0, pal.bg);
    match pal.look.backdrop {
        Backdrop::Glow => {
            radial(
                p,
                r.left_top() + vec2(r.width() * 0.18, 0.0),
                vec2(r.width() * 0.55, r.height() * 0.85),
                fade(pal.primary, 0.10),
                fade(pal.primary, 0.0),
            );
            radial(
                p,
                r.right_bottom() - vec2(r.width() * 0.12, 0.0),
                vec2(r.width() * 0.5, r.height() * 0.7),
                fade(pal.tertiary, 0.06),
                fade(pal.tertiary, 0.0),
            );
        }
        Backdrop::Vignette => {
            radial(p, r.center(), vec2(r.width() * 0.7, r.height() * 0.8), fade(pal.primary, 0.03), fade(pal.primary, 0.0));
        }
        Backdrop::Gradient => vgrad(p, r, shade(pal.bg, 0.04), shade(pal.bg, -0.3)),
        Backdrop::Flat => {}
    }
}

/// The strip behind the toolbar.
pub fn toolbar_strip(p: &Painter, r: Rect, pal: &Pal) {
    match pal.look.panel {
        PanelStyle::Bezel => {
            let r = r.expand2(vec2(1.0, 1.0));
            vgrad(p, r, shade(pal.border, 0.16), shade(pal.border, -0.2));
            brushed(p, r, 1.0);
            p.rect_stroke(r, 3.0, stroke(1.0, Color32::from_black_alpha(140)), StrokeKind::Inside);
            p.line_segment([r.left_top() + vec2(3.0, 1.0), r.right_top() + vec2(-3.0, 1.0)], stroke(1.0, Color32::from_white_alpha(18)));
        }
        PanelStyle::Crt => {
            p.line_segment([r.left_bottom() + vec2(0.0, 2.0), r.right_bottom() + vec2(0.0, 2.0)], stroke(1.0, pal.grid_strong));
        }
        PanelStyle::Paper => {
            p.line_segment([r.left_bottom() + vec2(0.0, 2.5), r.right_bottom() + vec2(0.0, 2.5)], stroke(1.0, pal.text));
        }
        _ => {}
    }
}

/// Panel behind a module.
pub fn panel(p: &Painter, rect: Rect, pal: &Pal) {
    match pal.look.panel {
        PanelStyle::Flat => {
            p.rect_filled(rect, pal.rounding, pal.panel);
            if pal.borders {
                p.rect_stroke(rect, pal.rounding, stroke(1.0, pal.border), StrokeKind::Inside);
            }
        }
        PanelStyle::Crt => {
            p.rect_filled(rect, pal.rounding, shade(pal.panel, -0.3));
            let inner = rect.shrink(1.0);
            p.rect_filled(inner, pal.rounding, pal.panel);
            radial(p, inner.center(), inner.size() * 0.62, fade(shade(pal.panel, 0.06), 1.0), fade(pal.panel, 0.0));
            if pal.borders {
                p.rect_stroke(rect, pal.rounding, stroke(1.0, pal.border), StrokeKind::Inside);
            }
            brackets(p, rect.shrink(3.0), 7.0, stroke(1.0, fade(pal.primary, 0.35)));
        }
        PanelStyle::Card => {
            let cr = egui::CornerRadius::same(pal.rounding.round().clamp(0.0, 30.0) as u8);
            let shadow = egui::epaint::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(120) };
            p.add(shadow.as_shape(rect, cr));
            p.rect_filled(rect, cr, shade(pal.panel, 0.025));
            let sheen = Rect::from_min_max(
                pos2(rect.left() + 1.0, rect.top() + pal.rounding.min(rect.height() * 0.3)),
                pos2(rect.right() - 1.0, rect.bottom() - pal.rounding.min(rect.height() * 0.3)),
            );
            vgrad(p, sheen, fade(pal.panel, 0.0), fade(shade(pal.panel, -0.35), 0.6));
            if pal.borders {
                p.rect_stroke(rect, cr, stroke(1.0, mix(pal.border, pal.primary, 0.12)), StrokeKind::Inside);
            }
            let w = rect.width() - pal.rounding * 2.0;
            if w > 10.0 {
                edge_light(
                    p,
                    Rect::from_min_size(pos2(rect.left() + pal.rounding, rect.top()), vec2(w, 1.0)),
                    Color32::from_white_alpha(38),
                );
            }
        }
        PanelStyle::Bezel => {
            vgrad(p, rect, shade(pal.border, 0.14), shade(pal.border, -0.22));
            brushed(p, rect, 1.0);
            p.rect_stroke(rect, 3.0, stroke(1.0, Color32::from_black_alpha(160)), StrokeKind::Inside);
            p.line_segment(
                [rect.left_top() + vec2(3.0, 1.0), rect.right_top() + vec2(-3.0, 1.0)],
                stroke(1.0, Color32::from_white_alpha(22)),
            );
            let screen = console_screen(rect);
            if screen.height() > 4.0 && screen.width() > 4.0 {
                p.rect_filled(screen, 2.0, pal.panel);
                vgrad(
                    p,
                    Rect::from_min_size(screen.min, vec2(screen.width(), 7.0f32.min(screen.height()))),
                    Color32::from_black_alpha(110),
                    Color32::TRANSPARENT,
                );
                p.rect_stroke(screen.expand(1.0), 2.5, stroke(1.0, Color32::from_black_alpha(170)), StrokeKind::Inside);
                p.line_segment(
                    [screen.left_bottom() + vec2(1.0, 1.0), screen.right_bottom() + vec2(-1.0, 1.0)],
                    stroke(1.0, Color32::from_white_alpha(20)),
                );
            }
            if rect.width() > 80.0 {
                screw(p, rect.left_top() + vec2(9.5, 10.5), 3.4, pal.border, 0.6);
                screw(p, rect.right_top() + vec2(-9.5, 10.5), 3.4, pal.border, 2.1);
            }
        }
        PanelStyle::Paper => {
            p.rect_filled(rect, 0.0, pal.panel);
            if pal.borders {
                p.rect_stroke(rect, 0.0, stroke(1.0, fade(pal.border, 0.16)), StrokeKind::Inside);
            }
            p.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), 3.0)), 0.0, pal.text);
        }
    }
}

/// The recessed display area inside a console panel.
pub fn console_screen(rect: Rect) -> Rect {
    Rect::from_min_max(rect.min + vec2(4.0, 20.0), rect.max - vec2(4.0, 4.0))
}

fn brackets(p: &Painter, r: Rect, len: f32, s: Stroke) {
    let l = len.min(r.width() * 0.3).min(r.height() * 0.3);
    for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.left_bottom(), 1.0, -1.0), (r.right_bottom(), -1.0, -1.0)]
    {
        p.line_segment([c, c + vec2(dx * l, 0.0)], s);
        p.line_segment([c, c + vec2(0.0, dy * l)], s);
    }
}

/// Drawn over a module after its content: scanlines, glass and the hover highlight.
pub fn panel_overlay(p: &Painter, rect: Rect, pal: &Pal, hover: f32) {
    let look = &pal.look;
    let hover = if look.hover_fx { hover } else { 0.0 };
    if look.panel == PanelStyle::Bezel {
        let screen = console_screen(rect);
        if screen.height() > 30.0 {
            let glass = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + screen.height() * 0.35));
            vgrad(p, glass, Color32::from_white_alpha(6), Color32::TRANSPARENT);
        }
    }
    if look.scanlines {
        let area = if look.panel == PanelStyle::Bezel { console_screen(rect) } else { rect.shrink(1.0) };
        let line = if pal.light { Color32::from_black_alpha(14) } else { Color32::from_black_alpha(58) };
        let mut m = Mesh::default();
        let drift = if look.motion { (pal.time * 6.0).rem_euclid(3.0) } else { 0.0 };
        let mut y = area.top() + drift;
        while y < area.bottom() {
            add_rect(&mut m, Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), (y + 1.0).min(area.bottom()))), line);
            y += 3.0;
        }
        p.add(m);
        if look.motion && area.height() > 4.0 {
            // A slow refresh band rolling down the screen.
            let h = area.height();
            let half = 50.0;
            let by = area.top() - half + (pal.time * 0.1).rem_euclid(1.0) * (h + 2.0 * half);
            let clip = |a: f32, b: f32| Rect::from_min_max(pos2(area.left(), a.max(area.top())), pos2(area.right(), b.min(area.bottom())));
            let peak = fade(pal.primary, 0.009);
            let up = clip(by - half, by);
            if up.height() > 0.0 {
                vgrad(p, up, fade(pal.primary, 0.0), peak);
            }
            let down = clip(by, by + half);
            if down.height() > 0.0 {
                vgrad(p, down, peak, fade(pal.primary, 0.0));
            }
        }
    }
    if hover <= 0.0 {
        return;
    }
    match look.panel {
        PanelStyle::Flat => {
            p.rect_stroke(rect, pal.rounding, stroke(1.0, fade(pal.primary, 0.45 * hover)), StrokeKind::Inside);
        }
        PanelStyle::Crt => brackets(p, rect.shrink(3.0), 10.0, stroke(1.5, fade(pal.primary, 0.9 * hover))),
        PanelStyle::Card => {
            let cr = egui::CornerRadius::same(pal.rounding.round().clamp(0.0, 30.0) as u8);
            p.rect_stroke(rect, cr, stroke(1.0, fade(pal.primary, 0.75 * hover)), StrokeKind::Inside);
            p.rect_stroke(rect.expand(1.5), cr, stroke(3.0, fade(pal.primary, 0.12 * hover)), StrokeKind::Inside);
        }
        PanelStyle::Bezel => {
            p.rect_stroke(console_screen(rect).expand(1.0), 2.5, stroke(1.0, fade(pal.primary, 0.5 * hover)), StrokeKind::Inside);
        }
        PanelStyle::Paper => {
            p.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width() * hover, 3.0)), 0.0, pal.secondary);
        }
    }
}
const MODULE_ORDER: [&str; 10] =
    ["SPECTRUM", "SPECTROGRAM", "WAVEFORM", "OSCILLOSCOPE", "STEREO", "LOUDNESS", "VU", "TUNER", "LOUDNESS HISTORY", "LOUDNESS REPORT"];

fn sentence_case(s: &str) -> String {
    s.split(' ')
        .enumerate()
        .map(|(i, w)| {
            if w.len() <= 3 || w.chars().any(|c| c.is_ascii_digit()) {
                w.to_owned()
            } else {
                let lower = w.to_lowercase();
                if i == 0 {
                    let mut c = lower.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                } else {
                    lower
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Module title. `text` is "NAME  ·  detail  ·  detail".
pub fn title(p: &Painter, rect: Rect, pal: &Pal, text: &str) {
    let (raw, meta) = match text.split_once("  ·  ") {
        Some((a, b)) => (a, Some(b)),
        None => (text, None),
    };
    let name = match pal.look.title_case {
        TitleCase::Upper => raw.to_uppercase(),
        TitleCase::Sentence => sentence_case(raw),
    };
    let top = rect.top();
    match pal.look.title {
        TitleStyle::Hidden => {}
        TitleStyle::Plain => {
            let r = p.text(rect.left_top() + vec2(8.0, 5.0), Align2::LEFT_TOP, &name, font_display(pal, 10.5), pal.dim);
            if let Some(m) = meta {
                p.text(pos2(r.right(), top + 5.0), Align2::LEFT_TOP, format!("  ·  {m}"), FontId::proportional(10.5), pal.dim);
            }
        }
        TitleStyle::Led => {
            let led = Rect::from_min_size(pos2(rect.left() + 10.0, top + 8.0), vec2(5.0, 5.0));
            p.rect_filled(led.expand(2.0), 1.0, fade(pal.primary, 0.18 * pal.glow));
            p.rect_filled(led, 0.0, shade(pal.primary, 0.2));
            let r = p.text(pos2(led.right() + 6.0, top + 4.0), Align2::LEFT_TOP, &name, font_display(pal, 11.5), shade(pal.primary, 0.25));
            if let Some(m) = meta {
                p.text(pos2(r.right() + 10.0, top + 5.0), Align2::LEFT_TOP, m.replace("  ·  ", " / "), FontId::proportional(10.0), pal.dim);
            }
        }
        TitleStyle::Accent => {
            let bar = Rect::from_min_size(pos2(rect.left() + 10.0, top + 6.0), vec2(3.0, 11.0));
            let mut m = Mesh::default();
            m.colored_vertex(bar.left_top(), pal.primary);
            m.colored_vertex(bar.right_top(), pal.primary);
            m.colored_vertex(bar.right_bottom(), pal.tertiary);
            m.colored_vertex(bar.left_bottom(), pal.tertiary);
            m.add_triangle(0, 1, 2);
            m.add_triangle(0, 2, 3);
            p.add(m);
            let r = p.text(pos2(bar.right() + 7.0, top + 4.5), Align2::LEFT_TOP, &name, font_display(pal, 12.0), pal.text);
            if let Some(m) = meta {
                p.text(pos2(r.right() + 10.0, top + 6.5), Align2::LEFT_TOP, m, FontId::monospace(9.5), pal.dim);
            }
        }
        TitleStyle::Plate => {
            let galley = p.layout_no_wrap(name, font_display(pal, 11.5), Color32::BLACK);
            // Clear of the bezel screws.
            let x0 = if pal.look.panel == PanelStyle::Bezel && rect.width() > 80.0 { rect.left() + 19.0 } else { rect.left() + 6.0 };
            let plate = Rect::from_min_size(pos2(x0, top + 4.0), vec2(galley.size().x + 12.0, 13.0));
            let cream = scale_color(Color32::from_rgb(232, 221, 194), pal.brightness);
            p.rect_filled(plate.translate(vec2(0.0, 1.0)), 1.5, Color32::from_black_alpha(120));
            vgrad(p, plate, shade(cream, 0.08), shade(cream, -0.1));
            p.rect_stroke(plate, 1.5, stroke(0.8, shade(cream, -0.45)), StrokeKind::Inside);
            let ink = scale_color(Color32::from_rgb(38, 32, 24), pal.brightness);
            p.galley(pos2(plate.left() + 6.0, plate.center().y - galley.size().y / 2.0), galley, ink);
            if let Some(m) = meta {
                p.text(
                    pos2(plate.right() + 8.0, plate.center().y),
                    Align2::LEFT_CENTER,
                    m.replace("  ·  ", "   "),
                    FontId::proportional(10.5),
                    shade(pal.dim, 0.05),
                );
            }
        }
        TitleStyle::Numbered => {
            let idx = MODULE_ORDER.iter().position(|n| *n == raw).map(|i| i + 1).unwrap_or(7);
            let r =
                p.text(pos2(rect.left() + 9.0, top + 7.0), Align2::LEFT_TOP, format!("{idx:02}"), FontId::monospace(9.5), pal.secondary);
            let r = p.text(pos2(r.right() + 6.0, top + 4.5), Align2::LEFT_TOP, &name, font_display(pal, 12.5), pal.text);
            if let Some(m) = meta {
                p.text(
                    pos2(r.right() + 10.0, top + 7.0),
                    Align2::LEFT_TOP,
                    m.replace("  ·  ", " / ").to_uppercase(),
                    FontId::monospace(8.5),
                    pal.dim,
                );
            }
        }
    }
}
pub fn small(p: &Painter, pos: Pos2, anchor: Align2, text: impl ToString, color: Color32) {
    p.text(pos, anchor, text, FontId::proportional(10.0), color);
}

pub fn mono(p: &Painter, pos: Pos2, anchor: Align2, text: impl ToString, size: f32, color: Color32) -> Rect {
    p.text(pos, anchor, text, FontId::monospace(size), color)
}

/// Floating readout box near `anchor`, kept inside `bounds`.
pub fn readout(p: &Painter, pal: &Pal, anchor: Pos2, bounds: Rect, text: String) {
    let galley = p.layout_no_wrap(text, FontId::monospace(11.0), pal.text);
    let size = galley.size() + vec2(10.0, 6.0);
    let mut min = anchor + vec2(14.0, -size.y - 10.0);
    if min.x + size.x > bounds.right() {
        min.x = anchor.x - 14.0 - size.x;
    }
    if min.y < bounds.top() {
        min.y = anchor.y + 14.0;
    }
    min.x = min.x.max(bounds.left());
    min.y = min.y.min(bounds.bottom() - size.y).max(bounds.top());
    let r = Rect::from_min_size(min, size);
    p.rect_filled(r, 4.0, pal.tooltip_bg());
    p.rect_stroke(r, 4.0, stroke(1.0, pal.grid_strong), StrokeKind::Inside);
    p.galley(r.min + vec2(5.0, 3.0), galley, pal.text);
}

/// Badge in a corner of a plot (for status like "FROZEN").
pub fn badge(p: &Painter, pos: Pos2, anchor: Align2, text: &str, bg: Color32, fg: Color32) -> Rect {
    let galley = p.layout_no_wrap(text.to_owned(), FontId::proportional(10.0), fg);
    let size = galley.size() + vec2(10.0, 4.0);
    let r = anchor.anchor_size(pos, size);
    p.rect_filled(r, 3.0, bg);
    p.galley(r.min + vec2(5.0, 2.0), galley, fg);
    r
}

#[inline]
pub fn db_to_y(db: f32, min: f32, max: f32, plot: Rect) -> f32 {
    let t = ((db - min) / (max - min).max(1e-3)).clamp(0.0, 1.0);
    plot.bottom() - t * plot.height()
}

#[inline]
pub fn y_to_db(y: f32, min: f32, max: f32, plot: Rect) -> f32 {
    min + (plot.bottom() - y) / plot.height().max(1.0) * (max - min)
}

pub fn freq_grid_x(p: &Painter, pal: &Pal, plot: Rect, axis: &FreqAxis, labels: bool) {
    for (f, major) in axis.ticks() {
        let x = plot.left() + axis.to_t(f) * plot.width();
        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, if major { pal.grid_strong } else { pal.grid }));
        if major && labels {
            small(p, pos2(x, plot.bottom() + 2.0), Align2::CENTER_TOP, fmt_freq(f), pal.dim);
        }
    }
}

pub fn freq_grid_y(p: &Painter, pal: &Pal, plot: Rect, axis: &FreqAxis, labels: bool) {
    for (f, major) in axis.ticks() {
        let y = plot.bottom() - axis.to_t(f) * plot.height();
        p.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            stroke(1.0, if major { with_alpha(pal.grid_strong, 0.5) } else { with_alpha(pal.grid, 0.3) }),
        );
        if major && labels {
            small(p, pos2(plot.left() + 3.0, y), Align2::LEFT_CENTER, fmt_freq(f), pal.dim);
        }
    }
}

pub fn db_grid(p: &Painter, pal: &Pal, plot: Rect, min: f32, max: f32, labels: bool) {
    let step = nice_step((max - min) / (plot.height() / 28.0).max(1.0)).max(1.0);
    let mut d = (min / step).ceil() * step;
    while d <= max + 0.01 {
        let y = db_to_y(d, min, max, plot);
        p.line_segment([pos2(plot.left(), y), pos2(plot.right(), y)], stroke(1.0, pal.grid));
        if labels {
            small(p, pos2(plot.left() - 4.0, y), Align2::RIGHT_CENTER, format!("{d:.0}"), pal.dim);
        }
        d += step;
    }
}

/// Vertical gradient fill between a polyline and a baseline.
pub fn fill_under(points: &[Pos2], base: f32, top: Color32, bottom: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (i, p) in points.iter().enumerate() {
        mesh.colored_vertex(*p, top);
        mesh.colored_vertex(pos2(p.x, base), bottom);
        if i > 0 {
            let b = i as u32 * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    mesh
}

/// Fill with a per-point color at the curve and a fixed color at the base.
pub fn fill_under_colored(points: &[(Pos2, Color32)], base: f32, bottom: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (i, (p, c)) in points.iter().enumerate() {
        mesh.colored_vertex(*p, *c);
        mesh.colored_vertex(pos2(p.x, base), bottom);
        if i > 0 {
            let b = i as u32 * 2;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    mesh
}

pub fn add_rect(mesh: &mut Mesh, r: Rect, c: Color32) {
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(r.left_top(), c);
    mesh.colored_vertex(r.right_top(), c);
    mesh.colored_vertex(r.right_bottom(), c);
    mesh.colored_vertex(r.left_bottom(), c);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

pub fn polyline(points: Vec<Pos2>, width: f32, color: Color32) -> Shape {
    Shape::line(points, stroke(width, color))
}

/// Dashed polyline (for reference curves).
pub fn dashed(p: &Painter, points: &[Pos2], width: f32, color: Color32, dash: f32) {
    let mut acc = 0.0;
    let mut on = true;
    let mut seg: Vec<Pos2> = Vec::new();
    for w in points.windows(2) {
        let d = w[0].distance(w[1]);
        if on {
            if seg.is_empty() {
                seg.push(w[0]);
            }
            seg.push(w[1]);
        }
        acc += d;
        if acc >= dash {
            acc = 0.0;
            if on && seg.len() > 1 {
                p.add(Shape::line(std::mem::take(&mut seg), stroke(width, color)));
            }
            seg.clear();
            on = !on;
        }
    }
    if on && seg.len() > 1 {
        p.add(Shape::line(seg, stroke(width, color)));
    }
}

/// A horizontal or vertical level bar with colored zones up to `db`.
#[allow(clippy::too_many_arguments)]
pub fn level_bar(p: &Painter, pal: &Pal, rect: Rect, db: f32, min: f32, max: f32, zones: &[(f32, Color32)], vertical: bool, bg: Color32) {
    let zone_at = |d: f32| -> Color32 {
        for (i, &(until, c)) in zones.iter().enumerate() {
            if d < until || i + 1 == zones.len() {
                return c;
            }
        }
        pal.good
    };
    let style = pal.look.meters;
    if matches!(style, MeterStyle::Ladder | MeterStyle::Segmented) && !zones.is_empty() {
        // LED ladder: every segment is visible, unlit ones only faintly.
        let ladder = style == MeterStyle::Ladder;
        p.rect_filled(rect, 1.0, if ladder && !pal.light { Color32::from_black_alpha(150) } else { bg });
        let inner = rect.shrink(if ladder { 1.0 } else { 0.0 });
        let len = if vertical { inner.height() } else { inner.width() };
        let pitch = pal.look.segment.clamp(2.0, 16.0);
        let gap = (pitch / 3.0).max(1.0);
        let n = ((len + gap) / pitch).floor().max(1.0) as usize;
        let step = (len + gap) / n as f32;
        let mut mesh = Mesh::default();
        for i in 0..n {
            let a = i as f32 * step;
            let b = a + step - gap;
            let d = min + (a + b) * 0.5 / len * (max - min);
            let c = zone_at(d);
            let lit = min + a / len * (max - min) < db;
            let col = if lit { c } else { fade(c, if ladder { 0.13 } else { 0.08 }) };
            let r = if vertical {
                Rect::from_min_max(pos2(inner.left(), inner.bottom() - b), pos2(inner.right(), inner.bottom() - a))
            } else {
                Rect::from_min_max(pos2(inner.left() + a, inner.top()), pos2(inner.left() + b, inner.bottom()))
            };
            add_rect(&mut mesh, r, col);
            if lit && ladder {
                let hl = if vertical {
                    Rect::from_min_size(r.min, vec2(r.width(), 1.0))
                } else {
                    Rect::from_min_size(r.min, vec2(1.0, r.height()))
                };
                add_rect(&mut mesh, hl, Color32::from_white_alpha(40));
            }
        }
        p.add(mesh);
        return;
    }
    let glow = style == MeterStyle::Glow;
    let round = if pal.rounding < 0.5 || pal.look.panel == PanelStyle::Paper {
        0.0
    } else if glow {
        (if vertical { rect.width() } else { rect.height() } * 0.5).min(3.0)
    } else {
        2.0
    };
    p.rect_filled(rect, round, bg);
    let t = ((db - min) / (max - min)).clamp(0.0, 1.0);
    if t <= 0.0 {
        return;
    }
    let mut start = min;
    for (i, &(until, color)) in zones.iter().enumerate() {
        let end = if i + 1 == zones.len() { max } else { until };
        let a = ((start - min) / (max - min)).clamp(0.0, 1.0);
        let b = ((end.min(db) - min) / (max - min)).clamp(0.0, 1.0);
        if b > a {
            let r = if vertical {
                Rect::from_min_max(
                    pos2(rect.left(), rect.bottom() - b * rect.height()),
                    pos2(rect.right(), rect.bottom() - a * rect.height()),
                )
            } else {
                Rect::from_min_max(pos2(rect.left() + a * rect.width(), rect.top()), pos2(rect.left() + b * rect.width(), rect.bottom()))
            };
            p.rect_filled(r, 0.0, color);
        }
        if db <= end {
            break;
        }
        start = end;
    }
    if glow {
        let c = zone_at(db);
        let cap = if vertical {
            let y = rect.bottom() - t * rect.height();
            Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + 2.0))
        } else {
            let x = rect.left() + t * rect.width();
            Rect::from_min_max(pos2(x - 2.0, rect.top()), pos2(x, rect.bottom()))
        };
        p.rect_filled(cap.expand(3.0), 3.0, fade(c, 0.22 * pal.glow));
        p.rect_filled(cap, 0.0, shade(c, 0.55));
    }
}
pub fn split_top(r: Rect, h: f32, gap: f32) -> (Rect, Rect) {
    let h = h.clamp(0.0, r.height());
    let top = Rect::from_min_max(r.min, pos2(r.max.x, r.min.y + h));
    let rest = Rect::from_min_max(pos2(r.min.x, (r.min.y + h + gap).min(r.max.y)), r.max);
    (top, rest)
}

pub fn split_bottom(r: Rect, h: f32, gap: f32) -> (Rect, Rect) {
    let h = h.clamp(0.0, r.height());
    let bottom = Rect::from_min_max(pos2(r.min.x, r.max.y - h), r.max);
    let rest = Rect::from_min_max(r.min, pos2(r.max.x, (r.max.y - h - gap).max(r.min.y)));
    (rest, bottom)
}

pub fn split_right(r: Rect, w: f32, gap: f32) -> (Rect, Rect) {
    let w = w.clamp(0.0, r.width());
    let right = Rect::from_min_max(pos2(r.max.x - w, r.min.y), r.max);
    let rest = Rect::from_min_max(r.min, pos2((r.max.x - w - gap).max(r.min.x), r.max.y));
    (rest, right)
}

pub fn split_left(r: Rect, w: f32, gap: f32) -> (Rect, Rect) {
    let w = w.clamp(0.0, r.width());
    let left = Rect::from_min_max(r.min, pos2(r.min.x + w, r.max.y));
    let rest = Rect::from_min_max(pos2((r.min.x + w + gap).min(r.max.x), r.min.y), r.max);
    (left, rest)
}

/// Multi-band color from low/mid/high magnitudes.
pub fn band_color(pal: &Pal, low: f32, mid: f32, high: f32) -> Color32 {
    let sum = (low + mid + high).max(1e-9);
    let (a, b, c) = (low / sum, mid / sum, high / sum);
    let f = |i: usize| {
        let v = [pal.low, pal.mid, pal.high];
        let ch = |col: Color32| match i {
            0 => col.r(),
            1 => col.g(),
            _ => col.b(),
        } as f32;
        let x = ch(v[0]) * a + ch(v[1]) * b + ch(v[2]) * c;
        // Normalize so the dominant component is bright.
        x
    };
    let (r, g, b2) = (f(0), f(1), f(2));
    let m = r.max(g).max(b2).max(1.0);
    let k = 255.0 / m * pal.brightness;
    Color32::from_rgb((r * k) as u8, (g * k) as u8, (b2 * k) as u8)
}
