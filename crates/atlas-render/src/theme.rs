//! The map's two looks (SDD 4.4): Night, the default, and Blueprint. One
//! [`Theme`] value carries the design tokens of SDD 4.4 and the shader
//! styling; [`Renderer::set_theme`](crate::Renderer::set_theme) switches at
//! run time.
//!
//! The token colours are the SDD 4.4 table exactly. The styling numbers
//! (`glass`, `rim`, `outline_px`, `ambient`, `fill_lift`) are not in the SDD:
//! they are the implementer's choice, to be judged on Jon's Mac (#108).

use atlas_core::EdgeKind;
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
    /// Label colour of a landmark's name (SDD 10) and of a hub's mark (6.3).
    /// Not SDD 4.4 tokens: the implementer's choice (#557, #604), gold and
    /// coral at Night, dark amber and rust on Blueprint's light ground, each
    /// at least 4.5:1 against the ground.
    pub landmark_text: [u8; 3],
    pub hub_text: [u8; 3],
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
            landmark_text: [0xFF, 0xD1, 0x66],
            hub_text: [0xFF, 0x9F, 0x6B],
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
            landmark_text: [0x8A, 0x4B, 0x00],
            hub_text: [0xA8, 0x3A, 0x12],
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

    /// The ribbon colour of edge kind `kind` (SDD 6.1 colour families,
    /// #437). The SDD names families, not values: these are the
    /// implementer's choice, from the Okabe-Ito colour-blind-safe set where
    /// it has the family (Blueprint), lightened for the dark ground at
    /// Night; colour is never the only cue (line style, hover card).
    #[must_use]
    pub const fn ribbon_colour(&self, kind: EdgeKind) -> [u8; 3] {
        let i = kind.value() as usize;
        match self.id {
            ThemeId::Night => RIBBON_NIGHT[i],
            ThemeId::Blueprint => RIBBON_BLUEPRINT[i],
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

/// Ribbon colours at Night, by [`EdgeKind`] value: imports blue (the
/// depends-on token), calls cyan, uses type slate, inherits violet, reads
/// and writes orange, sends and receives amber, loads green, configured by
/// grey, tests teal (the handled token), generates grey (drawn dotted),
/// changes with pink.
const RIBBON_NIGHT: [[u8; 3]; 13] = [
    [0x5C, 0xC8, 0xFF],
    [0x7F, 0xE6, 0xF2],
    [0x9A, 0xA8, 0xC2],
    [0xB7, 0x9C, 0xFF],
    [0xFF, 0x9A, 0x4D],
    [0xFF, 0x9A, 0x4D],
    [0xF0, 0xD0, 0x40],
    [0xF0, 0xD0, 0x40],
    [0x6F, 0xD8, 0x7A],
    [0xA6, 0xAC, 0xB6],
    [0x3F, 0xD0, 0xB0],
    [0x8E, 0x94, 0xA0],
    [0xFF, 0x8F, 0xC8],
];

/// Ribbon colours in Blueprint, by [`EdgeKind`] value, in the same
/// families, dark enough for the light ground.
const RIBBON_BLUEPRINT: [[u8; 3]; 13] = [
    [0x00, 0x72, 0xB2],
    [0x14, 0x84, 0xA8],
    [0x5B, 0x66, 0x78],
    [0x7A, 0x52, 0xB8],
    [0xD5, 0x5E, 0x00],
    [0xD5, 0x5E, 0x00],
    [0x9A, 0x70, 0x00],
    [0x9A, 0x70, 0x00],
    [0x2E, 0x84, 0x3C],
    [0x70, 0x75, 0x80],
    [0x00, 0x86, 0x62],
    [0x80, 0x85, 0x90],
    [0xB0, 0x4E, 0x8A],
];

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

    /// WCAG contrast ratio of two sRGB colours.
    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let lum = |c: [u8; 3]| {
            let [r, g, b] = linear(c);
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn ribbon_colours_stand_out_from_the_ground() {
        for t in [Theme::night(), Theme::blueprint()] {
            for v in 0..13u8 {
                let k = EdgeKind::from_value(v).unwrap();
                let c = t.ribbon_colour(k);
                let r = contrast(c, t.ground);
                assert!(r >= 3.0, "{:?} {k:?}: contrast {r:.2}", t.id);
            }
        }
    }

    #[test]
    fn landmark_and_hub_labels_read_against_the_ground() {
        // #604: at least 4.5:1 (WCAG AA for text) on each theme's ground,
        // and told apart from the theme's plain label ink.
        for t in [Theme::night(), Theme::blueprint()] {
            for (what, c) in [("landmark", t.landmark_text), ("hub", t.hub_text)] {
                let r = contrast(c, t.ground);
                assert!(r >= 4.5, "{:?} {what}: contrast {r:.2}", t.id);
                assert_ne!(c, t.text, "{:?} {what}", t.id);
            }
            assert_ne!(t.landmark_text, t.hub_text);
        }
        let b = Theme::blueprint();
        eprintln!(
            "Blueprint landmark {:.2}:1, hub {:.2}:1; Night landmark {:.2}:1, hub {:.2}:1",
            contrast(b.landmark_text, b.ground),
            contrast(b.hub_text, b.ground),
            contrast(Theme::night().landmark_text, Theme::night().ground),
            contrast(Theme::night().hub_text, Theme::night().ground),
        );
    }

    #[test]
    fn ribbon_families_are_told_apart() {
        // Kinds of different families never share a colour; reads and
        // writes, and sends and receives, are one family each.
        for t in [Theme::night(), Theme::blueprint()] {
            let family = |v: u8| match v {
                5 => 4,
                7 => 6,
                v => v,
            };
            for a in 0..13u8 {
                for b in 0..13u8 {
                    let (ka, kb) = (
                        EdgeKind::from_value(a).unwrap(),
                        EdgeKind::from_value(b).unwrap(),
                    );
                    let same = t.ribbon_colour(ka) == t.ribbon_colour(kb);
                    assert_eq!(same, family(a) == family(b), "{:?} {ka:?} {kb:?}", t.id);
                }
            }
            assert_eq!(t.ribbon_colour(EdgeKind::Imports), t.depends_on);
        }
        let n = Theme::night();
        assert_eq!(n.ribbon_colour(EdgeKind::Tests), n.handled);
    }

    #[test]
    fn linear_ends() {
        assert_eq!(srgb_to_linear(0), 0.0);
        assert!((srgb_to_linear(255) - 1.0).abs() < 1e-12);
    }
}
