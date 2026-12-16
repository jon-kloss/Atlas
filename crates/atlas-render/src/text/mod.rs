//! Text in the scene (SDD 18.5 "Labels", 18.8): baked multi-channel signed
//! distance field fonts, simple layout, and the items the text pass draws.
//!
//! Which labels to show and where is not decided here (#111): callers hand
//! [`Renderer::draw_text`](crate::Renderer::draw_text) a list of
//! [`TextItem`]s.

mod font;
mod layout;

use glam::{DVec3, Vec2};

pub use font::{Font, FontError, FontFace, Glyph, decode_page, page_rgba};
pub use layout::{GlyphQuad, Line, layout, layout_line};

/// Where a text item is pinned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextAnchor {
    /// A world position (cells, `f64`): projected each frame, then the text
    /// is drawn flat on the screen at its pixel size. Hidden when behind the
    /// eye.
    World(DVec3),
    /// A screen position in physical pixels from the top-left of the target.
    Screen(Vec2),
}

/// Horizontal placement of the line against the anchor. The baseline is
/// always at the anchor (plus [`TextItem::offset_px`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    /// The line starts at the anchor.
    #[default]
    Left,
    /// The line is centred on the anchor.
    Center,
    /// The line ends at the anchor.
    Right,
}

/// One line of text to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    pub text: String,
    pub face: FontFace,
    pub anchor: TextAnchor,
    /// Pixels per em, physical pixels, before the renderer's text scale
    /// ([`Renderer::set_text_scale`](crate::Renderer::set_text_scale)).
    pub size_px: f32,
    pub align: TextAlign,
    /// Shift from the anchor in physical pixels (x right, y down), before
    /// the text scale.
    pub offset_px: Vec2,
    /// Fill colour, sRGB bytes with straight alpha.
    pub color: [u8; 4],
    /// A dark outline for legibility over buildings, sRGB with straight
    /// alpha; `None` for no halo.
    pub halo: Option<[u8; 4]>,
    /// A box behind the whole line, sRGB with straight alpha, reaching
    /// [`BACKING_PAD_EM`] beyond the text on every side; `None` for none.
    /// It keeps a label readable over bright, busy ribbons (#604).
    pub backing: Option<[u8; 4]>,
}

impl TextItem {
    /// White Plex Sans with a dark halo, left-aligned at `anchor`.
    #[must_use]
    pub fn new(text: impl Into<String>, anchor: TextAnchor, size_px: f32) -> Self {
        Self {
            text: text.into(),
            face: FontFace::Sans,
            anchor,
            size_px,
            align: TextAlign::Left,
            offset_px: Vec2::ZERO,
            color: [0xF2, 0xF4, 0xF8, 0xFF],
            halo: Some(DEFAULT_HALO),
            backing: None,
        }
    }
}

/// How far a [`TextItem::backing`] reaches beyond the text, in ems.
pub const BACKING_PAD_EM: f32 = 0.15;

/// The texture coordinates of a backing box: off the page, which the text
/// shader reads as "fill the quad".
pub(crate) const BACKING_UV: [f32; 4] = [-1.0, -1.0, -1.0, -1.0];

/// The default halo: the night ground colour, nearly opaque.
pub const DEFAULT_HALO: [u8; 4] = [0x07, 0x0B, 0x18, 0xE0];

/// Smallest and largest text scale (SDD 17.4: 80% to 200%).
pub const TEXT_SCALE_MIN: f32 = 0.8;
pub const TEXT_SCALE_MAX: f32 = 2.0;

/// One laid-out glyph ready for the text pass, before the anchor is made
/// relative to the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedGlyph {
    pub anchor: TextAnchor,
    /// Quad top-left and size, pixels, relative to the anchor at text
    /// scale 1.
    pub rect: [f32; 4],
    pub uv: [f32; 4],
    pub color: u32,
    pub halo: u32,
}

/// Glyphs per face, in item order: what the text pass draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PlacedText {
    pub faces: [Vec<PlacedGlyph>; 2],
}

impl PlacedText {
    pub fn glyphs(&self) -> usize {
        self.faces.iter().map(Vec::len).sum()
    }
}

fn pack(c: [u8; 4]) -> u32 {
    u32::from_le_bytes(c)
}

/// Lays out every item: one list of glyphs per face. Items with a
/// non-finite anchor or offset, or a size that is not a positive finite
/// number, are dropped (they would draw nothing but still cost a draw).
pub(crate) fn place(items: &[TextItem]) -> PlacedText {
    let mut placed = PlacedText::default();
    for item in items {
        let finite = match item.anchor {
            TextAnchor::World(p) => p.is_finite(),
            TextAnchor::Screen(p) => p.is_finite(),
        } && item.offset_px.is_finite()
            && item.size_px.is_finite()
            && item.size_px > 0.0;
        if !finite {
            continue;
        }
        let font = Font::get(item.face);
        let line = layout_line(font, &item.text, item.size_px);
        let shift = match item.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => -0.5 * line.width,
            TextAlign::Right => -line.width,
        };
        let halo = item.halo.map_or(0, pack);
        let color = pack(item.color);
        let out = &mut placed.faces[item.face.index()];
        if let Some(backing) = item.backing {
            // Drawn before the glyphs of the line, so they go over it.
            let pad = BACKING_PAD_EM * item.size_px;
            let top = font.ascender.max(0.0) * item.size_px + pad;
            let bottom = (-font.descender).max(0.0) * item.size_px + pad;
            out.push(PlacedGlyph {
                anchor: item.anchor,
                rect: [
                    shift + item.offset_px.x - pad,
                    item.offset_px.y - top,
                    line.width + 2.0 * pad,
                    top + bottom,
                ],
                uv: BACKING_UV,
                color: pack(backing),
                halo: 0,
            });
        }
        out.extend(line.quads.iter().map(|q| PlacedGlyph {
            anchor: item.anchor,
            rect: [
                q.offset[0] + shift + item.offset_px.x,
                q.offset[1] + item.offset_px.y,
                q.size[0],
                q.size[1],
            ],
            uv: q.uv,
            color,
            halo,
        }));
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_groups_by_face_and_aligns() {
        let mut a = TextItem::new("ab", TextAnchor::Screen(Vec2::new(100.0, 50.0)), 20.0);
        a.align = TextAlign::Right;
        let mut b = TextItem::new("cd e", TextAnchor::World(DVec3::new(1.0, 2.0, 3.0)), 10.0);
        b.face = FontFace::Mono;
        b.align = TextAlign::Center;
        b.halo = None;
        let placed = place(&[a.clone(), b]);
        assert_eq!(placed.faces[0].len(), 2);
        assert_eq!(placed.faces[1].len(), 3);
        assert_eq!(placed.glyphs(), 5);
        // Right-aligned: the last glyph ends near the anchor.
        let width = layout_line(Font::get(FontFace::Sans), "ab", 20.0).width;
        let first = placed.faces[0][0];
        let unaligned = layout(Font::get(FontFace::Sans), "ab", 20.0)[0];
        assert!((first.rect[0] - (unaligned.offset[0] - width)).abs() < 1e-4);
        assert_eq!(placed.faces[1][0].halo, 0);
        assert!(placed.faces.iter().flatten().all(|g| g.uv != BACKING_UV));
        assert_ne!(first.halo, 0);
    }

    #[test]
    fn non_finite_items_are_dropped() {
        let bad = TextItem::new("x", TextAnchor::World(DVec3::new(f64::NAN, 0.0, 0.0)), 12.0);
        let mut bad2 = TextItem::new("x", TextAnchor::Screen(Vec2::ZERO), 12.0);
        bad2.offset_px = Vec2::new(f32::INFINITY, 0.0);
        let mut bad3 = TextItem::new("x", TextAnchor::Screen(Vec2::ZERO), 0.0);
        let mut bad4 = bad3.clone();
        bad4.size_px = f32::NAN;
        bad3.face = FontFace::Mono;
        assert_eq!(place(&[bad, bad2, bad3, bad4]).glyphs(), 0);
    }

    #[test]
    fn a_backing_box_goes_first_and_covers_the_line() {
        let mut a = TextItem::new("hub", TextAnchor::Screen(Vec2::new(10.0, 40.0)), 20.0);
        let plain = place(std::slice::from_ref(&a));
        a.backing = Some([1, 2, 3, 200]);
        let backed = place(std::slice::from_ref(&a));
        let (p, b) = (&plain.faces[0], &backed.faces[0]);
        assert_eq!(b.len(), p.len() + 1);
        assert_eq!(&b[1..], &p[..]);
        let bx = b[0];
        assert_eq!(bx.uv, BACKING_UV);
        assert_eq!(bx.color, u32::from_le_bytes([1, 2, 3, 200]));
        assert_eq!(bx.halo, 0);
        for g in p {
            let r = g.rect;
            assert!(r[0] >= bx.rect[0] && r[0] + r[2] <= bx.rect[0] + bx.rect[2] + 1.0);
            assert!(r[1] >= bx.rect[1] - 1.0 && r[1] + r[3] <= bx.rect[1] + bx.rect[3] + 1.0);
        }
    }
}
