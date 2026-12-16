use egui::Color32;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorStop {
    pub pos: f32,
    pub color: Color32,
}

/// A gradient mapped onto a 0..1 range (usually a level between a floor and a ceiling).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorMap {
    pub name: String,
    pub stops: Vec<ColorStop>,
}

fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

impl ColorMap {
    pub fn from_hex(name: &str, colors: &[u32]) -> Self {
        let n = colors.len().max(2) - 1;
        Self {
            name: name.to_owned(),
            stops: colors
                .iter()
                .enumerate()
                .map(|(i, &c)| ColorStop {
                    pos: i as f32 / n as f32,
                    color: hex(c),
                })
                .collect(),
        }
    }

    pub fn eval(&self, t: f32) -> Color32 {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        match self.stops.len() {
            0 => Color32::BLACK,
            1 => self.stops[0].color,
            _ => {
                let first = &self.stops[0];
                if t <= first.pos {
                    return first.color;
                }
                for w in self.stops.windows(2) {
                    if t <= w[1].pos {
                        let span = (w[1].pos - w[0].pos).max(1e-6);
                        return lerp_color(w[0].color, w[1].color, (t - w[0].pos) / span);
                    }
                }
                self.stops[self.stops.len() - 1].color
            }
        }
    }

    pub fn lut(&self) -> Vec<Color32> {
        (0..256).map(|i| self.eval(i as f32 / 255.0)).collect()
    }

    pub fn sort(&mut self) {
        self.stops
            .sort_by(|a, b| a.pos.partial_cmp(&b.pos).unwrap_or(std::cmp::Ordering::Equal));
    }

    pub fn builtins() -> Vec<ColorMap> {
        vec![
            Self::from_hex(
                "Inferno",
                &[0x000004, 0x1b0c41, 0x4a0c6b, 0x781c6d, 0xa52c60, 0xcf4446, 0xed6925, 0xfb9b06, 0xf7d13d, 0xfcffa4],
            ),
            Self::from_hex(
                "Magma",
                &[0x000004, 0x180f3d, 0x440f76, 0x721f81, 0x9e2f7f, 0xcd4071, 0xf1605d, 0xfd9668, 0xfeca8d, 0xfcfdbf],
            ),
            Self::from_hex(
                "Viridis",
                &[0x440154, 0x482878, 0x3e4989, 0x31688e, 0x26828e, 0x1f9e89, 0x35b779, 0x6ece58, 0xb5de2b, 0xfde725],
            ),
            Self::from_hex(
                "Turbo",
                &[
                    0x30123b, 0x4145ab, 0x4675ed, 0x39a2fc, 0x1bcfd4, 0x24eca6, 0x61fc6c, 0xa4fc3b, 0xd1e834, 0xf3c63a,
                    0xfe9b2d, 0xf36315, 0xd93806, 0xb11901, 0x7a0402,
                ],
            ),
            Self::from_hex("Classic", &[0x05070a, 0x0a2a40, 0x0f6b8f, 0x27b3d6, 0x9fe8ff, 0xffffff]),
            Self::from_hex("Ice", &[0x000000, 0x0b1a33, 0x123d6b, 0x1f6fa8, 0x3fa8d8, 0x9ad8f0, 0xffffff]),
            Self::from_hex("Fire", &[0x000000, 0x3b0000, 0x8a0f00, 0xd63a00, 0xff8000, 0xffd040, 0xffffff]),
            Self::from_hex("Synthwave", &[0x0b0019, 0x2a0a4a, 0x6a0f8e, 0xd1159a, 0xff5c8a, 0xffb36b, 0xfff3b0]),
            Self::from_hex("Forest", &[0x020604, 0x0b2a17, 0x145a2e, 0x2f8f3a, 0x8cc63f, 0xe8f59c]),
            Self::from_hex("Grayscale", &[0x000000, 0xffffff]),
            Self::from_hex("Phosphor", &[0x020503, 0x06210f, 0x0c4a22, 0x169c45, 0x39ff7a, 0xc8ffd8, 0xffffff]),
            Self::from_hex("Neon", &[0x05050b, 0x1a1040, 0x3d1f8f, 0x7c5cff, 0x00d4ff, 0x9ff3ff, 0xffffff]),
            Self::from_hex("Amber", &[0x0d0a07, 0x2e1c0b, 0x6b3a10, 0xb86a17, 0xf2a93b, 0xffe2a8, 0xfff8ea]),
            Self::from_hex("Ink", &[0xefebe3, 0xc9c2b4, 0x8a8378, 0x3a3631, 0x111111, 0xff4a1c]),
        ]
    }

    pub fn builtin(name: &str) -> ColorMap {
        Self::builtins()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| Self::builtins().remove(0))
    }
}

macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident => $label:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            #[default]
            $($(#[$vm])* $v),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];

            pub fn label(self) -> &'static str {
                match self {
                    $($name::$v => $label),+
                }
            }
        }
    };
}

choice!(
    /// How each module's panel is drawn.
    PanelStyle {
        Flat => "Flat",
        Crt => "CRT screen",
        Card => "Floating card",
        Bezel => "Metal bezel",
        Paper => "Paper sheet",
    }
);

choice!(
    TitleStyle {
        Plain => "Plain",
        Led => "Channel LED",
        Accent => "Accent bar",
        Plate => "Label plate",
        Numbered => "Numbered",
        Hidden => "Hidden",
    }
);

choice!(
    TitleCase {
        Upper => "UPPERCASE",
        Sentence => "Sentence case",
    }
);

choice!(
    /// Level bars (loudness, peak and RMS meters).
    MeterStyle {
        Solid => "Solid",
        Segmented => "Segmented",
        Ladder => "LED ladder",
        Glow => "Glowing cap",
    }
);

choice!(
    VuFace {
        /// Cream for VU, dark for PPMs.
        Auto => "Auto",
        Dark => "Dark",
        Cream => "Backlit cream",
        Phosphor => "Phosphor",
        Neon => "Neon sweep",
        Paper => "Paper",
    }
);

choice!(
    /// Behind the panels.
    Backdrop {
        Flat => "Flat",
        Glow => "Color glow",
        Vignette => "Vignette",
        Gradient => "Gradient",
    }
);

choice!(
    LogoStyle {
        Text => "Text",
        Box => "Boxed meter",
        Gem => "Gem",
        Led => "Power LED",
        Word => "Wordmark",
    }
);

choice!(
    /// Fonts bundled with Graticule (see assets/fonts/FONTS.md).
    FontChoice {
        Default => "Default (Ubuntu / Hack)",
        ShareTechMono => "Share Tech Mono",
        Vt323 => "VT323 (pixel)",
        SpaceGrotesk => "Space Grotesk",
        SpaceGroteskBold => "Space Grotesk Bold",
        JetBrainsMono => "JetBrains Mono",
        BarlowCondensed => "Barlow Condensed",
        IbmPlexMono => "IBM Plex Mono",
        Dseg7 => "DSEG7 (seven-segment)",
        Archivo => "Archivo",
        ArchivoBlack => "Archivo Black",
        SpaceMono => "Space Mono",
    }
);

/// Everything about how the interface is drawn, apart from colors. The styles are presets of
/// this; every part can be mixed and matched.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub panel: PanelStyle,
    pub title: TitleStyle,
    pub title_case: TitleCase,
    pub meters: MeterStyle,
    /// LED segment pitch in points.
    pub segment: f32,
    pub vu_face: VuFace,
    pub backdrop: Backdrop,
    pub logo: LogoStyle,
    pub text_font: FontChoice,
    pub title_font: FontChoice,
    pub number_font: FontChoice,
    pub mono_font: FontChoice,
    /// Big readouts sit in a dark window with the unlit segments showing.
    pub lcd_readouts: bool,
    /// Bloom around traces, 0..1.
    pub glow: f32,
    /// White-hot center on glowing traces.
    pub hot_core: bool,
    pub scanlines: bool,
    /// 0..1, how strongly grid lines show.
    pub grid_opacity: f32,
    /// Space between panels in points.
    pub gap: f32,
    /// Small animations: blinking cursor, drifting scanlines, the live logo meter.
    pub motion: bool,
    /// Panels light up under the pointer.
    pub hover_fx: bool,
}

impl Default for Look {
    fn default() -> Self {
        Skin::Neon.look()
    }
}

impl Look {
    pub fn fonts(&self) -> [FontChoice; 4] {
        [self.text_font, self.title_font, self.number_font, self.mono_font]
    }
}

/// Style presets. Colors come from the theme; the style decides how things are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Skin {
    /// The original flat look.
    #[default]
    Classic,
    /// Vintage lab equipment: glowing phosphor traces, graticules, scanlines.
    Phosphor,
    /// Deep ink cards, soft neon glow, geometric type.
    Neon,
    /// Analog mixing console: brushed bezels, cream label plates, LED ladders, 7-segment readouts.
    Console,
    /// Print-inspired: paper, ink rules, big numerals, one loud accent.
    Editorial,
}

impl Skin {
    pub const ALL: &'static [Skin] = &[Skin::Classic, Skin::Phosphor, Skin::Neon, Skin::Console, Skin::Editorial];

    pub fn label(self) -> &'static str {
        match self {
            Skin::Classic => "Classic",
            Skin::Phosphor => "Phosphor lab",
            Skin::Neon => "Neon ink",
            Skin::Console => "Analog console",
            Skin::Editorial => "Editorial",
        }
    }

    pub fn look(self) -> Look {
        use FontChoice as F;
        let base = Look {
            panel: PanelStyle::Flat,
            title: TitleStyle::Plain,
            title_case: TitleCase::Upper,
            meters: MeterStyle::Solid,
            segment: 3.0,
            vu_face: VuFace::Auto,
            backdrop: Backdrop::Flat,
            logo: LogoStyle::Text,
            text_font: F::Default,
            title_font: F::Default,
            number_font: F::Default,
            mono_font: F::Default,
            lcd_readouts: false,
            glow: 0.0,
            hot_core: false,
            scanlines: false,
            grid_opacity: 1.0,
            gap: 5.0,
            motion: true,
            hover_fx: true,
        };
        match self {
            Skin::Classic => base,
            Skin::Phosphor => Look {
                panel: PanelStyle::Crt,
                title: TitleStyle::Led,
                meters: MeterStyle::Segmented,
                vu_face: VuFace::Phosphor,
                backdrop: Backdrop::Vignette,
                logo: LogoStyle::Box,
                text_font: F::ShareTechMono,
                title_font: F::ShareTechMono,
                number_font: F::Vt323,
                mono_font: F::ShareTechMono,
                glow: 0.85,
                hot_core: true,
                scanlines: true,
                ..base
            },
            Skin::Neon => Look {
                panel: PanelStyle::Card,
                title: TitleStyle::Accent,
                title_case: TitleCase::Sentence,
                meters: MeterStyle::Glow,
                vu_face: VuFace::Neon,
                backdrop: Backdrop::Glow,
                logo: LogoStyle::Gem,
                text_font: F::SpaceGrotesk,
                title_font: F::SpaceGroteskBold,
                number_font: F::SpaceGroteskBold,
                mono_font: F::JetBrainsMono,
                glow: 0.6,
                ..base
            },
            Skin::Console => Look {
                panel: PanelStyle::Bezel,
                title: TitleStyle::Plate,
                meters: MeterStyle::Ladder,
                segment: 4.5,
                vu_face: VuFace::Cream,
                backdrop: Backdrop::Gradient,
                logo: LogoStyle::Led,
                text_font: F::BarlowCondensed,
                title_font: F::BarlowCondensed,
                number_font: F::Dseg7,
                mono_font: F::IbmPlexMono,
                lcd_readouts: true,
                glow: 0.3,
                ..base
            },
            Skin::Editorial => Look {
                panel: PanelStyle::Paper,
                title: TitleStyle::Numbered,
                title_case: TitleCase::Sentence,
                vu_face: VuFace::Paper,
                logo: LogoStyle::Word,
                text_font: F::Archivo,
                title_font: F::ArchivoBlack,
                number_font: F::ArchivoBlack,
                mono_font: F::SpaceMono,
                ..base
            },
        }
    }

    /// The built-in theme designed around this style.
    pub fn theme(self) -> Theme {
        match self {
            Skin::Classic => Theme::builtins().into_iter().find(|t| t.name == "Dark").unwrap_or_default(),
            Skin::Phosphor => Theme::phosphor(),
            Skin::Neon => Theme::neon(),
            Skin::Console => Theme::console(),
            Skin::Editorial => Theme::editorial(),
        }
    }

    /// The preset a look matches exactly, if any.
    pub fn matching(look: &Look) -> Option<Skin> {
        Skin::ALL.iter().copied().find(|s| s.look() == *look)
    }
}

/// Colors and styling shared by every module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub background: Color32,
    pub panel: Color32,
    pub border: Color32,
    pub grid: Color32,
    pub grid_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub primary: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub band_low: Color32,
    pub band_mid: Color32,
    pub band_high: Color32,
    pub rounding: f32,
    pub line_width: f32,
    /// 0.1..1.0, dims the whole interface.
    pub brightness: f32,
    pub show_borders: bool,
    pub look: Look,
    /// Color map that suits the theme (offered when the theme is picked).
    pub color_map: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self::neon()
    }
}

impl Theme {
    #[allow(clippy::too_many_arguments)]
    fn make(
        name: &str,
        bg: u32,
        panel: u32,
        border: u32,
        grid: u32,
        grid_strong: u32,
        text: u32,
        text_dim: u32,
        primary: u32,
        secondary: u32,
        tertiary: u32,
    ) -> Self {
        Self {
            name: name.to_owned(),
            background: hex(bg),
            panel: hex(panel),
            border: hex(border),
            grid: hex(grid),
            grid_strong: hex(grid_strong),
            text: hex(text),
            text_dim: hex(text_dim),
            primary: hex(primary),
            secondary: hex(secondary),
            tertiary: hex(tertiary),
            good: hex(0x4cd964),
            warn: hex(0xffcc00),
            bad: hex(0xff453a),
            band_low: hex(0xff4d4d),
            band_mid: hex(0x4dff73),
            band_high: hex(0x4d8cff),
            rounding: 6.0,
            line_width: 1.5,
            brightness: 1.0,
            show_borders: true,
            look: Skin::Classic.look(),
            color_map: "Inferno".to_owned(),
        }
    }

    pub fn phosphor() -> Self {
        let mut t = Self::make(
            "Phosphor", 0x030604, 0x07100a, 0x183322, 0x0c2214, 0x174a28, 0xbaf7c8, 0x4f8f5f, 0x39ff7a, 0xffb000,
            0x4de8ff,
        );
        t.good = hex(0x39ff7a);
        t.warn = hex(0xffb000);
        t.bad = hex(0xff4a3d);
        t.band_low = hex(0xffb000);
        t.band_mid = hex(0x39ff7a);
        t.band_high = hex(0x4de8ff);
        t.rounding = 3.0;
        t.line_width = 1.4;
        t.look = Skin::Phosphor.look();
        t.color_map = "Phosphor".into();
        t
    }

    pub fn neon() -> Self {
        let mut t = Self::make(
            "Neon Ink", 0x06060c, 0x0e0f1a, 0x1f2236, 0x161929, 0x262b45, 0xeceefa, 0x7e84aa, 0x8a6cff, 0x00d4ff,
            0xff4fa3,
        );
        t.good = hex(0x2fe0b4);
        t.warn = hex(0xffc857);
        t.bad = hex(0xff4d6d);
        t.band_low = hex(0xff4fa3);
        t.band_mid = hex(0x8a6cff);
        t.band_high = hex(0x00d4ff);
        t.rounding = 12.0;
        t.line_width = 1.8;
        t.look = Skin::Neon.look();
        t.color_map = "Neon".into();
        t
    }

    pub fn console() -> Self {
        let mut t = Self::make(
            "Console", 0x15120e, 0x1d1915, 0x3b342b, 0x2a251f, 0x3e372d, 0xefe6d2, 0x9c917c, 0xf2a93b, 0xe8dcc0,
            0xd2553f,
        );
        t.good = hex(0x9ccc4a);
        t.warn = hex(0xf2a93b);
        t.bad = hex(0xe4402c);
        t.band_low = hex(0xe4402c);
        t.band_mid = hex(0xf2a93b);
        t.band_high = hex(0x9fd3c7);
        t.rounding = 4.0;
        t.line_width = 1.5;
        t.look = Skin::Console.look();
        t.color_map = "Amber".into();
        t
    }

    pub fn editorial() -> Self {
        let mut t = Self::make(
            "Editorial", 0xeeeae1, 0xf6f3ec, 0x141414, 0xdcd6ca, 0xb5ad9e, 0x121212, 0x6d675d, 0x121212, 0xff4a1c,
            0x8a8378,
        );
        t.good = hex(0x2a2a2a);
        t.warn = hex(0xff8a3d);
        t.bad = hex(0xff3d00);
        t.band_low = hex(0xff4a1c);
        t.band_mid = hex(0x121212);
        t.band_high = hex(0x8a8378);
        t.rounding = 0.0;
        t.line_width = 1.6;
        t.look = Skin::Editorial.look();
        t.color_map = "Ink".into();
        t
    }

    pub fn editorial_night() -> Self {
        let mut t = Self::editorial();
        t.name = "Editorial Night".into();
        t.background = hex(0x0d0d0d);
        t.panel = hex(0x111111);
        t.border = hex(0xeeeae1);
        t.grid = hex(0x222222);
        t.grid_strong = hex(0x3a3a3a);
        t.text = hex(0xeeeae1);
        t.text_dim = hex(0x8c867b);
        t.primary = hex(0xeeeae1);
        t.good = hex(0xd8d2c6);
        t.band_mid = hex(0xeeeae1);
        t.color_map = "Grayscale".into();
        t
    }

    pub fn builtins() -> Vec<Theme> {
        let mut light = Self::make(
            "Light", 0xe9ebef, 0xf8f9fb, 0xcfd3db, 0xe2e5ea, 0xc9ced8, 0x1c1f26, 0x6b7280, 0x0a84ff, 0xff7a00,
            0x8e44ef,
        );
        light.good = hex(0x1fa34a);
        light.warn = hex(0xd99a00);
        light.band_low = hex(0xe03131);
        light.band_mid = hex(0x2f9e44);
        light.band_high = hex(0x1c7ed6);
        let mut mono = Self::make(
            "Mono", 0x0a0a0a, 0x141414, 0x262626, 0x1f1f1f, 0x333333, 0xf0f0f0, 0x8a8a8a, 0xffffff, 0xb0b0b0,
            0x808080,
        );
        mono.band_low = hex(0x9a9a9a);
        mono.band_mid = hex(0xcfcfcf);
        mono.band_high = hex(0xffffff);
        vec![
            Self::phosphor(),
            Self::neon(),
            Self::console(),
            Self::editorial(),
            Self::editorial_night(),
            Self::make(
                "Dark", 0x0c0d11, 0x14161c, 0x242730, 0x1e2129, 0x2e323e, 0xd6dae3, 0x767d8c, 0x5ac8fa, 0xff9f43,
                0xaf82ff,
            ),
            Self::make(
                "Midnight", 0x05080f, 0x0b1120, 0x18223a, 0x121a2e, 0x1f2b48, 0xd8e2f5, 0x6f7f9e, 0x4f8cff, 0x00e0c6,
                0xc77dff,
            ),
            Self::make(
                "Synthwave", 0x0d0221, 0x170a33, 0x2d1458, 0x241046, 0x3a1d6e, 0xf5e9ff, 0x9a85c2, 0xff2a6d, 0x05d9e8,
                0xffd319,
            ),
            Self::make(
                "Forest", 0x070c09, 0x0f1712, 0x1d2b22, 0x17231b, 0x24372a, 0xe0eadf, 0x7d917f, 0x8cc63f, 0xf2b134,
                0x57c4a5,
            ),
            mono,
            light,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_distinct_and_recognized() {
        for &a in Skin::ALL {
            assert_eq!(Skin::matching(&a.look()), Some(a));
            assert_eq!(a.theme().look, a.look(), "{a:?} theme carries its look");
        }
        let mut custom = Skin::Phosphor.look();
        custom.panel = PanelStyle::Card;
        assert_eq!(Skin::matching(&custom), None);
    }

    #[test]
    fn look_survives_serialization_and_old_files() {
        let mut t = Theme::console();
        t.look.title = TitleStyle::Hidden;
        t.look.gap = 9.0;
        let json = serde_json::to_string(&t).unwrap();
        let back: Theme = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
        // Themes saved before the look existed still load.
        let old: Theme = serde_json::from_str(r#"{"name":"Old","skin":"Phosphor","glow":0.5,"scanlines":true}"#).unwrap();
        assert_eq!(old.name, "Old");
        let partial: Look = serde_json::from_str(r#"{"panel":"Bezel"}"#).unwrap();
        assert_eq!(partial.panel, PanelStyle::Bezel);
    }
}
