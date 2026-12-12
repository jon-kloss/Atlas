//! The map's two looks (SDD 4.4): Night, the default, and Blueprint. One
//! [`Theme`] value carries the design tokens of SDD 4.4 and the shader
//! styling; [`Renderer::set_theme`](crate::Renderer::set_theme) switches at
//! run time.
//!
//! The token colours are the SDD 4.4 table exactly. The styling numbers
//! (`glass`, `rim`, `outline_px`, `ambient`, `fill_lift`) are not in the SDD:
//! they are the implementer's choice, to be judged on Jon's Mac (#108).

use atlas_scene::ThemeRamps;

/// Which built-in theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeId {
    /// Near-black navy ground, dark glass buildings, rims glowing in the lens
    /// colour.
    #[default]
    Night,
    /// Off-white ground, ink outlines, flat fills.
    Blueprint,
}

impl ThemeId {
    /// Both themes, Night first.
    pub const ALL: [ThemeId; 2] = [ThemeId::Night, ThemeId::Blueprint];

    /// The theme's name as settings and command lines spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ThemeId::Night => "night",
            ThemeId::Blueprint => "blueprint",
        }
    }

    /// The theme named `name` (`night` or `blueprint`, any case).
    #[must_use]
    pub fn parse(name: &str) -> Option<ThemeId> {
        Self::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The other theme: what a toggle switches to.
    #[must_use]
    pub const fn toggled(self) -> ThemeId {
        match self {
            ThemeId::Night => ThemeId::Blueprint,
            ThemeId::Blueprint => ThemeId::Night,
        }
    }

    /// The built-in theme.
    #[must_use]
    pub const fn theme(self) -> Theme {
        match self {
            ThemeId::Night => Theme::night(),
            ThemeId::Blueprint => Theme::blueprint(),
        }
    }
}

/// How the shader draws buildings, blocks and plates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapStyle {
    /// Dark glass bodies in the lens colour, a rim term and face edges
    /// glowing in the lens colour.
    Glass,
    /// Flat light fills in the lens colour and ink outlines along every
    /// face border; plates are thin outlines in their colour.
    Ink,
}

impl MapStyle {
    /// The value the shader reads (`style.x` in `Globals`).
    #[must_use]
    pub const fn shader_value(self) -> f32 {
        match self {
            MapStyle::Glass => 0.0,
            MapStyle::Ink => 1.0,
        }
    }
}

/// A map theme: the SDD 4.4 design tokens as sRGB bytes, and the shader
/// styling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub id: ThemeId,
    /// Ground.
    pub ground: [u8; 3],
    /// Panel colour; the interface draws it at `panel_opacity`.
    pub panel: [u8; 3],
    pub panel_opacity: f32,
    pub text: [u8; 3],
    pub quiet_text: [u8; 3],
    /// Accent: selection and flows.
    pub accent: [u8; 3],
    /// Depends on.
    pub depends_on: [u8; 3],
    /// Used by, and risk.
    pub used_by: [u8; 3],
    /// Handled, and good.
    pub handled: [u8; 3],
    pub style: MapStyle,
    /// Glass: how much of the lens colour a building body keeps, 0 to 1
    /// (lower is darker glass). Ink: unused.
    pub glass: f32,
    /// Glass: strength of the rim term `(1 - n.v)^3` in the lens colour.
    /// Ink: unused.
    pub rim: f32,
    /// Width of the glowing edges (Glass) or ink outlines (Ink), in physical
    /// pixels at any zoom.
    pub outline_px: f32,
    /// Light that reaches faces turned away from the sun, 0 to 1. Glass: the
    /// floor of the Lambert term. Ink: the side faces' shade against the
    /// roof (1 = no difference).
    pub ambient: f32,
    /// Ink: how far the fill is lifted from the lens colour towards white,
    /// 0 to 1. Glass: unused.
    pub fill_lift: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::night()
    }
}

impl Theme {
    /// Night (SDD 4.4), the default.
    #[must_use]
    pub const fn night() -> Theme {
        Theme {
            id: ThemeId::Night,
            ground: [0x07, 0x0B, 0x18],
            panel: [0x0F, 0x17, 0x2B],
            panel_opacity: 0.90,
            text: [0xE9, 0xEF, 0xFB],
            quiet_text: [0x93, 0xA3, 0xC4],
            accent: [0xFF, 0xB8, 0x4D],
            depends_on: [0x5C, 0xC8, 0xFF],
            used_by: [0xFF, 0x7A, 0x6B],
            handled: [0x3F, 0xD0, 0xB0],
            style: MapStyle::Glass,
            glass: 0.35,
            rim: 0.6,
            outline_px: 1.5,
            ambient: 0.3,
            fill_lift: 0.0,
        }
    }

    /// Blueprint (SDD 4.4).
    #[must_use]
    pub const fn blueprint() -> Theme {
        Theme {
            id: ThemeId::Blueprint,
            ground: [0xF4, 0xF1, 0xEA],
            panel: [0xFF, 0xFF, 0xFF],
            panel_opacity: 0.92,
            text: [0x1B, 0x24, 0x33],
            quiet_text: [0x5B, 0x66, 0x78],
            accent: [0xB8, 0x66, 0x0A],
            depends_on: [0x00, 0x72, 0xB2],
            used_by: [0xD5, 0x5E, 0x00],
            handled: [0x00, 0x9E, 0x73],
            style: MapStyle::Ink,
            glass: 1.0,
            rim: 0.0,
            outline_px: 1.25,
            ambient: 0.88,
            fill_lift: 0.35,
        }
    }

    /// The ink of Blueprint's outlines: the theme's text colour (an
    /// assumption: SDD 4.4 names no outline colour).
    #[must_use]
    pub const fn ink(&self) -> [u8; 3] {
        self.text
    }

    /// The ends of the sequential lens ramp the scene builds lens sets with
    /// for this theme (#98). Hand them to the scene worker on a switch.
    #[must_use]
    pub const fn ramps(&self) -> ThemeRamps {
        match self.id {
            ThemeId::Night => ThemeRamps::NIGHT,
            ThemeId::Blueprint => ThemeRamps::BLUEPRINT,
        }
    }

    /// The SDD 4.4 colour tokens as `(name, sRGB)`, named as the web layer's
    /// CSS custom properties (`--ground` and so on). The panel colour is the
    /// opaque one (`--panel-opaque`); `--panel` carries the opacity.
    #[must_use]
    pub const fn tokens(&self) -> [(&'static str, [u8; 3]); 8] {
        [
            ("ground", self.ground),
            ("panel-opaque", self.panel),
            ("text", self.text),
            ("quiet-text", self.quiet_text),
            ("accent", self.accent),
            ("depends-on", self.depends_on),
            ("used-by", self.used_by),
            ("handled", self.handled),
        ]
    }
}

/// `#RRGGBB` as sRGB bytes, or `None` when it is not one.
#[must_use]
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// One sRGB byte in linear light.
pub(crate) fn srgb_to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// An sRGB colour in linear light.
pub(crate) fn linear(c: [u8; 3]) -> [f64; 3] {
    c.map(srgb_to_linear)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> [u8; 3] {
        parse_hex(s).unwrap_or_else(|| panic!("bad hex {s}"))
    }

    /// Token name, Night value, Night hex, Blueprint value, Blueprint hex.
    type Row = (&'static str, [u8; 3], &'static str, [u8; 3], &'static str);

    /// The SDD 4.4 token table, copied as written there.
    #[test]
    fn tokens_match_sdd_table() {
        let n = Theme::night();
        let b = Theme::blueprint();
        let rows: [Row; 8] = [
            ("Ground", n.ground, "#070B18", b.ground, "#F4F1EA"),
            ("Panel", n.panel, "#0F172B", b.panel, "#FFFFFF"),
            ("Text", n.text, "#E9EFFB", b.text, "#1B2433"),
            (
                "Quiet text",
                n.quiet_text,
                "#93A3C4",
                b.quiet_text,
                "#5B6678",
            ),
            ("Accent", n.accent, "#FFB84D", b.accent, "#B8660A"),
            (
                "Depends on",
                n.depends_on,
                "#5CC8FF",
                b.depends_on,
                "#0072B2",
            ),
            ("Used by", n.used_by, "#FF7A6B", b.used_by, "#D55E00"),
            ("Handled", n.handled, "#3FD0B0", b.handled, "#009E73"),
        ];
        for (name, night, night_hex, blue, blue_hex) in rows {
            assert_eq!(night, hex(night_hex), "Night {name}");
            assert_eq!(blue, hex(blue_hex), "Blueprint {name}");
        }
        assert!((n.panel_opacity - 0.90).abs() < 1e-6);
        assert!((b.panel_opacity - 0.92).abs() < 1e-6);
    }

    #[test]
    fn ramps_end_on_depends_on() {
        for id in ThemeId::ALL {
            let t = id.theme();
            assert_eq!(t.id, id);
            assert_eq!(t.ramps().high, t.depends_on, "{id:?}");
        }
    }

    #[test]
    fn ids_parse_and_toggle() {
        assert_eq!(ThemeId::parse("night"), Some(ThemeId::Night));
        assert_eq!(ThemeId::parse(" Blueprint "), Some(ThemeId::Blueprint));
        assert_eq!(ThemeId::parse("day"), None);
        assert_eq!(ThemeId::Night.toggled(), ThemeId::Blueprint);
        assert_eq!(ThemeId::Blueprint.toggled(), ThemeId::Night);
        assert_eq!(Theme::default(), Theme::night());
    }

    #[test]
    fn styles_differ() {
        assert_eq!(Theme::night().style, MapStyle::Glass);
        assert_eq!(Theme::blueprint().style, MapStyle::Ink);
        assert_eq!(MapStyle::Glass.shader_value(), 0.0);
        assert_eq!(MapStyle::Ink.shader_value(), 1.0);
        for t in [Theme::night(), Theme::blueprint()] {
            assert!(t.outline_px > 0.0);
            for v in [t.glass, t.rim, t.ambient, t.fill_lift] {
                assert!((0.0..=1.0).contains(&v));
            }
        }
    }

    #[test]
    fn hex_parse() {
        assert_eq!(parse_hex("#070b18"), Some([7, 11, 24]));
        assert_eq!(parse_hex("070b18"), None);
        assert_eq!(parse_hex("#07b18"), None);
        assert_eq!(parse_hex("#07g018"), None);
    }

    #[test]
    fn linear_ends() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert!((srgb_to_linear(255) - 1.0).abs() < 1e-12);
    }
}
