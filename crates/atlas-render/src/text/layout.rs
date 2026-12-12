//! Simple text layout: one line, left to right, advance plus pair kerning.
//! No shaping, no right-to-left, no line breaks; a character the atlas lacks
//! is drawn as U+FFFD (#110 assumption for M1).

use super::font::Font;

/// One glyph to draw, in physical pixels relative to the pen origin (the
/// left end of the baseline), y down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    /// The code point drawn (U+FFFD for a replaced character).
    pub code_point: u32,
    /// Top-left corner of the quad, pixels, y down from the baseline.
    pub offset: [f32; 2],
    /// Width and height of the quad, pixels.
    pub size: [f32; 2],
    /// Texture coordinates on the page: u0, v0 (top-left), u1, v1.
    pub uv: [f32; 4],
}

/// A laid-out line: the quads and the pen's final position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub quads: Vec<GlyphQuad>,
    /// Advance width of the whole line, pixels.
    pub width: f32,
}

/// Lays out `text` in `font` at `size_px` pixels per em: the glyph quads,
/// left to right. Characters with no outline (spaces) advance the pen and
/// give no quad.
#[must_use]
pub fn layout(font: &Font, text: &str, size_px: f32) -> Vec<GlyphQuad> {
    layout_line(font, text, size_px).quads
}

/// Like [`layout`], also giving the line's advance width.
#[must_use]
pub fn layout_line(font: &Font, text: &str, size_px: f32) -> Line {
    let size = if size_px.is_finite() {
        size_px.max(0.0)
    } else {
        0.0
    };
    let [pw, ph] = font.page_size.map(|s| s.max(1) as f32);
    let mut quads = Vec::with_capacity(text.len());
    let mut pen = 0.0f32;
    let mut prev: Option<u32> = None;
    for c in text.chars() {
        let g = font.glyph_or_replacement(c);
        if let Some(p) = prev {
            pen += font.kerning(p, g.code_point) * size;
        }
        if g.has_outline() {
            let [l, b, r, t] = g.plane;
            let [x, y, w, h] = g.atlas.map(f32::from);
            quads.push(GlyphQuad {
                code_point: g.code_point,
                offset: [pen + l * size, -t * size],
                size: [(r - l) * size, (t - b) * size],
                uv: [x / pw, y / ph, (x + w) / pw, (y + h) / ph],
            });
        }
        pen += g.advance * size;
        prev = Some(g.code_point);
    }
    Line { quads, width: pen }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::FontFace;

    #[test]
    fn advances_left_to_right_with_kerning() {
        let font = Font::get(FontFace::Sans);
        let quads = layout(font, "AVA", 20.0);
        assert_eq!(quads.len(), 3);
        assert!(quads[0].offset[0] < quads[1].offset[0]);
        assert!(quads[1].offset[0] < quads[2].offset[0]);
        let a = font.glyph('A').unwrap();
        let v = font.glyph('V').unwrap();
        let kern = font.kerning('A' as u32, 'V' as u32);
        assert!(kern < 0.0);
        let expected = (a.advance + kern + v.plane[0]) * 20.0;
        assert!((quads[1].offset[0] - expected).abs() < 1e-4);
    }

    #[test]
    fn width_scales_with_size_and_spaces_only_advance() {
        let font = Font::get(FontFace::Mono);
        let small = layout_line(font, "a b", 10.0);
        let big = layout_line(font, "a b", 40.0);
        assert_eq!(small.quads.len(), 2);
        assert!((big.width - 4.0 * small.width).abs() < 1e-3);
        let adv = font.glyph('a').unwrap().advance;
        assert!((small.width - 3.0 * adv * 10.0).abs() < 1e-4);
    }

    #[test]
    fn quads_sit_on_the_baseline_upright() {
        let font = Font::get(FontFace::Sans);
        let q = layout(font, "x", 40.0)[0];
        // Top above the baseline (negative y), bottom just below it (padding).
        assert!(q.offset[1] < 0.0);
        let bottom = q.offset[1] + q.size[1];
        assert!(bottom > 0.0 && bottom < 4.0, "bottom {bottom}");
        assert!(q.uv[0] < q.uv[2] && q.uv[1] < q.uv[3]);
    }

    #[test]
    fn unknown_characters_draw_the_replacement() {
        for face in FontFace::ALL {
            let font = Font::get(face);
            let quads = layout(font, "a\u{4E2D}\u{0}\n\u{1F600}b", 16.0);
            let cps: Vec<u32> = quads.iter().map(|q| q.code_point).collect();
            assert_eq!(cps, [0x61, 0xFFFD, 0xFFFD, 0xFFFD, 0xFFFD, 0x62]);
        }
    }

    #[test]
    fn degenerate_sizes_do_not_panic() {
        let font = Font::get(FontFace::Sans);
        assert!(layout(font, "", 16.0).is_empty());
        for size in [0.0, -5.0, f32::NAN, f32::INFINITY] {
            let line = layout_line(font, "ab", size);
            assert_eq!(line.width, 0.0);
            assert!(line.quads.iter().all(|q| q.size == [0.0, 0.0]));
        }
    }
}
