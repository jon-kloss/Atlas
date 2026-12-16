//! Labels on the map (#111): the renderer's side of
//! [`atlas_scene::labels`]. The scene chooses and places labels; here the
//! bundled fonts measure them ([`FontMeasure`]) and the placed labels become
//! [`TextItem`]s pinned to the screen ([`to_text_items`]).
//! [`MapRenderer`](crate::MapRenderer) runs both every frame once a label
//! source is set ([`MapRenderer::set_label_source`](crate::MapRenderer::set_label_source)).

use atlas_scene::{
    Focus, LabelFace, LabelKind, LabelSource, LabelStats, Labeler, PlacedLabel, TextMeasure,
};
use glam::Vec2;

use crate::clock::AnimId;
use crate::text::{DEFAULT_HALO, Font, FontFace, TextAnchor, TextItem};

/// The animation id label fades register under ([`crate::Animations`]).
pub const LABEL_FADE: AnimId = AnimId(0x4C42_4C53);

fn face(f: LabelFace) -> FontFace {
    match f {
        LabelFace::Sans => FontFace::Sans,
        LabelFace::Mono => FontFace::Mono,
    }
}

/// Advance widths from the bundled fonts: the same advances and kerning as
/// [`crate::text::layout_line`], without building quads.
#[derive(Clone, Copy, Debug, Default)]
pub struct FontMeasure;

impl TextMeasure for FontMeasure {
    fn width(&self, f: LabelFace, text: &str, size_px: f32) -> f32 {
        let font = Font::get(face(f));
        let mut pen = 0.0f32;
        let mut prev: Option<u32> = None;
        for c in text.chars() {
            let g = font.glyph_or_replacement(c);
            if let Some(p) = prev {
                pen += font.kerning(p, g.code_point);
            }
            pen += g.advance;
            prev = Some(g.code_point);
        }
        pen * size_px
    }

    fn extent(&self, f: LabelFace) -> [f32; 2] {
        let font = Font::get(face(f));
        [font.ascender.max(0.0), (-font.descender).max(0.0)]
    }
}

/// Opacity of the box behind a landmark's name or a hub's mark (#604):
/// the ground colour, so the label reads over bright ribbons.
pub const BACKING_ALPHA: u8 = 0xD8;

/// Label fill, halo and backing box for a label of `kind` and authored
/// `colour` in `theme`. Night is what the labels are authored in; Blueprint
/// is light ground, so labels take the theme's ink (quiet ink for the
/// dimmest kind) and a halo in the ground colour. Landmark names and hub
/// marks take the theme's own colours for them in both themes, on a box of
/// the ground colour (#604).
fn themed(
    kind: LabelKind,
    colour: [u8; 4],
    theme: &crate::Theme,
) -> ([u8; 4], [u8; 4], Option<[u8; 4]>) {
    let g = theme.ground;
    let with = |c: [u8; 3]| [c[0], c[1], c[2], colour[3]];
    let special = match kind {
        LabelKind::Landmark => Some(theme.landmark_text),
        LabelKind::Hub => Some(theme.hub_text),
        _ => None,
    };
    if let Some(ink) = special {
        return (
            with(ink),
            [g[0], g[1], g[2], DEFAULT_HALO[3]],
            Some([g[0], g[1], g[2], BACKING_ALPHA]),
        );
    }
    if theme.id != crate::ThemeId::Blueprint {
        return (colour, DEFAULT_HALO, None);
    }
    let ink = if colour[..3] == [0x9A, 0xA3, 0xB2] {
        theme.quiet_text
    } else {
        theme.text
    };
    (with(ink), [g[0], g[1], g[2], DEFAULT_HALO[3]], None)
}

/// Text items for placed labels: screen-pinned at each label's baseline,
/// with the label's alpha applied to the fill and the halo. Labels are
/// placed at their drawn size; `text_scale` is the renderer's, which it
/// applies again to each item's size, so it is divided out here.
pub fn to_text_items(
    labels: &[PlacedLabel],
    text_scale: f32,
    theme: &crate::Theme,
    out: &mut Vec<TextItem>,
) {
    let text_scale = if text_scale.is_finite() && text_scale > 0.0 {
        text_scale
    } else {
        1.0
    };
    for l in labels {
        let a = l.alpha.clamp(0.0, 1.0);
        let fade = |c: [u8; 4]| [c[0], c[1], c[2], (f32::from(c[3]) * a).round() as u8];
        let mut item = TextItem::new(
            l.text.clone(),
            TextAnchor::Screen(Vec2::new(l.origin[0], l.origin[1])),
            l.size_px / text_scale,
        );
        item.face = face(l.face);
        let (colour, halo, backing) = themed(l.key.kind, l.colour, theme);
        item.color = fade(colour);
        item.halo = Some(fade(halo));
        item.backing = backing.map(fade);
        out.push(item);
    }
}

/// A map's labels: the labeler, the caller's source and focus, and the
/// last frame's numbers.
pub(crate) struct MapLabels {
    pub labeler: Labeler,
    pub source: Box<dyn LabelSource + Send>,
    pub focus: Focus,
    pub stats: LabelStats,
    pub items: Vec<TextItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::layout_line;

    #[test]
    fn widths_match_the_layout() {
        for (f, text) in [
            (LabelFace::Sans, "AVATAR src/scene/labels.rs"),
            (LabelFace::Mono, "fn place(&mut self) -> Result<()>"),
            (LabelFace::Sans, "\u{2500} box and \u{4E2D}"),
        ] {
            let w = FontMeasure.width(f, text, 17.0);
            let l = layout_line(Font::get(face(f)), text, 17.0).width;
            assert!((w - l).abs() < 1e-3, "{text}: {w} vs {l}");
        }
        let [a, d] = FontMeasure.extent(LabelFace::Sans);
        assert!(a > 0.5 && a < 1.5 && d > 0.0 && d < 0.6, "{a} {d}");
    }

    #[test]
    fn blueprint_labels_take_the_theme_ink() {
        let bp = crate::ThemeId::Blueprint.theme();
        let k = LabelKind::District;
        let (fill, halo, backing) = themed(k, [0xF2, 0xF4, 0xF8, 0xFF], &bp);
        assert_eq!(fill[..3], bp.text);
        assert_eq!(halo[..3], bp.ground);
        assert_eq!(backing, None);
        let (quiet, _, _) = themed(LabelKind::LineNumber, [0x9A, 0xA3, 0xB2, 0xFF], &bp);
        assert_eq!(quiet[..3], bp.quiet_text);
        let night = crate::ThemeId::Night.theme();
        assert_eq!(
            themed(k, [1, 2, 3, 255], &night),
            ([1, 2, 3, 255], DEFAULT_HALO, None)
        );
    }

    #[test]
    fn landmarks_and_hubs_take_their_theme_colour_on_a_box() {
        // #604: gold on Night, dark amber on Blueprint (never the plain
        // ink), over a box of the ground colour so ribbons do not show
        // through.
        for theme in [crate::Theme::night(), crate::Theme::blueprint()] {
            for (kind, want) in [
                (LabelKind::Landmark, theme.landmark_text),
                (LabelKind::Hub, theme.hub_text),
            ] {
                let (fill, halo, backing) = themed(kind, kind.colour(), &theme);
                assert_eq!(fill[..3], want, "{:?} {kind:?}", theme.id);
                assert_eq!(halo[..3], theme.ground);
                let g = theme.ground;
                assert_eq!(backing, Some([g[0], g[1], g[2], BACKING_ALPHA]));
            }
        }
        let l = PlacedLabel {
            key: atlas_scene::LabelKey {
                kind: LabelKind::Landmark,
                id: 1,
                floor: 0,
            },
            text: "lib.rs".into(),
            face: LabelFace::Sans,
            size_px: 15.0,
            origin: [10.0, 20.0],
            rect: [10.0, 5.0, 50.0, 24.0],
            slot: atlas_scene::LabelSlot::Above,
            alpha: 0.5,
            colour: LabelKind::Landmark.colour(),
        };
        let mut out = Vec::new();
        to_text_items(&[l], 1.0, &crate::Theme::blueprint(), &mut out);
        assert_eq!(
            out[0].backing.unwrap()[3],
            (f32::from(BACKING_ALPHA) * 0.5).round() as u8
        );
    }

    #[test]
    fn printable_ascii_is_baked_in_both_faces() {
        for face in [FontFace::Sans, FontFace::Mono] {
            let font = Font::get(face);
            for c in '!'..='~' {
                assert!(
                    font.glyph(c).is_some_and(|g| g.has_outline()),
                    "{face:?} {c:?}"
                );
            }
        }
    }

    #[test]
    fn items_carry_alpha_and_face() {
        let l = PlacedLabel {
            key: atlas_scene::LabelKey {
                kind: atlas_scene::LabelKind::Signature,
                id: 4,
                floor: 1,
            },
            text: "fn a()".into(),
            face: LabelFace::Mono,
            size_px: 13.0,
            origin: [10.0, 20.0],
            rect: [10.0, 8.0, 50.0, 24.0],
            slot: atlas_scene::LabelSlot::Right,
            alpha: 0.5,
            colour: [200, 210, 220, 255],
        };
        let mut out = Vec::new();
        to_text_items(
            std::slice::from_ref(&l),
            1.0,
            &crate::ThemeId::Night.theme(),
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].face, FontFace::Mono);
        assert_eq!(out[0].color, [200, 210, 220, 128]);
        assert_eq!(out[0].anchor, TextAnchor::Screen(Vec2::new(10.0, 20.0)));
        assert_eq!(out[0].halo.unwrap()[3], 112);
        out.clear();
        to_text_items(&[l], 2.0, &crate::ThemeId::Night.theme(), &mut out);
        assert_eq!(out[0].size_px, 6.5, "the renderer scales it back to 13");
    }
}
