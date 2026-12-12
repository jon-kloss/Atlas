//! The baked fonts: the `.atlasfont` metrics table and the PNG page, both
//! committed under `assets/text/` and embedded in the binary. The bake tool
//! is `atlas-fontbake`; its crate documentation describes the format.

use std::sync::OnceLock;

/// The two bundled faces (SDD 4.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontFace {
    /// IBM Plex Sans: district names and interface text.
    #[default]
    Sans,
    /// IBM Plex Mono: module, file and symbol names (paths and code).
    Mono,
}

impl FontFace {
    pub const ALL: [FontFace; 2] = [FontFace::Sans, FontFace::Mono];

    /// Position in [`FontFace::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            FontFace::Sans => 0,
            FontFace::Mono => 1,
        }
    }

    fn files(self) -> (&'static [u8], &'static [u8]) {
        match self {
            FontFace::Sans => (
                include_bytes!("../../assets/text/plex-sans.atlasfont"),
                include_bytes!("../../assets/text/plex-sans.png"),
            ),
            FontFace::Mono => (
                include_bytes!("../../assets/text/plex-mono.atlasfont"),
                include_bytes!("../../assets/text/plex-mono.png"),
            ),
        }
    }
}

/// One glyph of a baked font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub code_point: u32,
    /// Advance, em.
    pub advance: f32,
    /// Outline box with the field's padding: left, bottom, right, top, em,
    /// y up from the baseline. All zero for a glyph with no outline.
    pub plane: [f32; 4],
    /// Rectangle on the page: x, y, width, height in texels, y down from the
    /// top. Width zero for a glyph with no outline.
    pub atlas: [u16; 4],
}

impl Glyph {
    /// Whether the glyph draws anything.
    #[must_use]
    pub fn has_outline(&self) -> bool {
        self.atlas[2] > 0 && self.atlas[3] > 0
    }
}

/// A baked font's metrics: glyphs by code point and kerning pairs.
#[derive(Clone, Debug)]
pub struct Font {
    /// Texels per em on the page.
    pub em_px: f32,
    /// Distance range of the field, texels.
    pub range_px: f32,
    /// Em, y up; the descender is negative.
    pub ascender: f32,
    pub descender: f32,
    pub line_gap: f32,
    pub page_size: [u32; 2],
    /// Sorted by code point.
    glyphs: Vec<Glyph>,
    /// Sorted by (left, right) code point; adjustment in em.
    kerning: Vec<(u32, u32, f32)>,
    /// Index of U+FFFD in `glyphs`.
    replacement: usize,
}

/// Why a `.atlasfont` table did not load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    BadMagic,
    UnsupportedVersion(u32),
    Truncated,
    /// More than one page per font; this renderer draws one.
    Pages(u32),
    Unsorted,
    NoReplacement,
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadMagic => f.write_str("not an .atlasfont table"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported .atlasfont version {v}"),
            Self::Truncated => f.write_str("truncated .atlasfont table"),
            Self::Pages(n) => write!(f, "{n} pages; one is supported"),
            Self::Unsorted => f.write_str("glyphs or kerning pairs out of order"),
            Self::NoReplacement => f.write_str("no U+FFFD glyph"),
        }
    }
}

impl std::error::Error for FontError {}

const HEADER_LEN: usize = 48;
const GLYPH_LEN: usize = 36;
const KERN_LEN: usize = 12;
const REPLACEMENT: u32 = 0xFFFD;

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (head, rest) = self.0.split_at(N);
        self.0 = rest;
        head.try_into().unwrap_or([0; N])
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take())
    }
}

impl Font {
    /// Parses a `.atlasfont` table.
    pub fn parse(bytes: &[u8]) -> Result<Font, FontError> {
        if bytes.len() < HEADER_LEN {
            return Err(FontError::Truncated);
        }
        if bytes[..4] != *b"ATLF" {
            return Err(FontError::BadMagic);
        }
        let mut r = Reader(&bytes[4..]);
        let version = r.u32();
        if version != 1 {
            return Err(FontError::UnsupportedVersion(version));
        }
        let em_px = r.f32();
        let range_px = r.f32();
        let ascender = r.f32();
        let descender = r.f32();
        let line_gap = r.f32();
        let page_size = [r.u32(), r.u32()];
        let pages = r.u32();
        if pages != 1 {
            return Err(FontError::Pages(pages));
        }
        let glyph_count = r.u32() as usize;
        let kern_count = r.u32() as usize;
        let need = glyph_count
            .checked_mul(GLYPH_LEN)
            .and_then(|g| kern_count.checked_mul(KERN_LEN)?.checked_add(g))
            .and_then(|n| n.checked_add(HEADER_LEN))
            .ok_or(FontError::Truncated)?;
        if bytes.len() < need {
            return Err(FontError::Truncated);
        }
        let mut glyphs = Vec::with_capacity(glyph_count);
        for _ in 0..glyph_count {
            let code_point = r.u32();
            let _glyph_id = r.u16();
            let _page = r.u16();
            let advance = r.f32();
            let plane = [r.f32(), r.f32(), r.f32(), r.f32()];
            let atlas = [r.u16(), r.u16(), r.u16(), r.u16()];
            glyphs.push(Glyph {
                code_point,
                advance,
                plane,
                atlas,
            });
        }
        let mut kerning = Vec::with_capacity(kern_count);
        for _ in 0..kern_count {
            kerning.push((r.u32(), r.u32(), r.f32()));
        }
        if !glyphs.windows(2).all(|w| w[0].code_point < w[1].code_point)
            || !kerning
                .windows(2)
                .all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1))
        {
            return Err(FontError::Unsorted);
        }
        let replacement = glyphs
            .binary_search_by_key(&REPLACEMENT, |g| g.code_point)
            .map_err(|_| FontError::NoReplacement)?;
        Ok(Font {
            em_px,
            range_px,
            ascender,
            descender,
            line_gap,
            page_size,
            glyphs,
            kerning,
            replacement,
        })
    }

    /// The bundled `face`, parsed once per process.
    ///
    /// # Panics
    /// If the embedded table does not parse, which the crate's tests rule
    /// out.
    #[must_use]
    pub fn get(face: FontFace) -> &'static Font {
        static FONTS: [OnceLock<Font>; 2] = [OnceLock::new(), OnceLock::new()];
        FONTS[face.index()]
            .get_or_init(|| Font::parse(face.files().0).expect("embedded .atlasfont table parses"))
    }

    /// The glyph for `c`, if baked.
    #[must_use]
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs
            .binary_search_by_key(&u32::from(c), |g| g.code_point)
            .ok()
            .map(|i| &self.glyphs[i])
    }

    /// The glyph for `c`, or U+FFFD when the atlas lacks it.
    #[must_use]
    pub fn glyph_or_replacement(&self, c: char) -> &Glyph {
        self.glyph(c).unwrap_or(&self.glyphs[self.replacement])
    }

    /// Every baked glyph, by code point.
    #[must_use]
    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }

    /// Kerning between two baked code points, em (usually negative).
    #[must_use]
    pub fn kerning(&self, left: u32, right: u32) -> f32 {
        self.kerning
            .binary_search_by(|&(l, r, _)| (l, r).cmp(&(left, right)))
            .map_or(0.0, |i| self.kerning[i].2)
    }

    /// Number of kerning pairs.
    #[must_use]
    pub fn kerning_pairs(&self) -> usize {
        self.kerning.len()
    }
}

/// The bundled `face`'s page as RGBA8 (linear data, not colour: upload as
/// `Rgba8Unorm`), width and height. Decoded from the embedded PNG on every
/// call: the text pass calls it once per face.
///
/// # Panics
/// If the embedded PNG does not decode, which the crate's tests rule out.
#[must_use]
pub fn page_rgba(face: FontFace) -> (Vec<u8>, u32, u32) {
    decode_page(face.files().1).expect("embedded text atlas page decodes")
}

/// Decodes an 8-bit RGBA PNG.
pub fn decode_page(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "image too large".to_string())?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!("unsupported bit depth {:?}", info.bit_depth));
    }
    // Red, green and blue hold the multi-channel field, alpha the true
    // distance: all four are needed.
    if info.color_type != png::ColorType::Rgba {
        return Err(format!("unsupported colour type {:?}", info.color_type));
    }
    Ok((buf, info.width, info.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_parse_with_replacement_and_latin() {
        for face in FontFace::ALL {
            let font = Font::get(face);
            assert_eq!(font.page_size, [1024, 1024]);
            assert!(font.em_px > 0.0 && font.range_px > 0.0);
            assert!(font.ascender > 0.0 && font.descender < 0.0);
            for c in (' '..='~').chain('\u{A0}'..='\u{17F}') {
                assert!(font.glyph(c).is_some(), "{face:?} lacks {c:?}");
            }
            assert!(font.glyph('\u{FFFD}').unwrap().has_outline());
            assert!(!font.glyph(' ').unwrap().has_outline());
            assert!(font.glyph('\u{4E2D}').is_none());
            assert_eq!(font.glyph_or_replacement('\u{4E2D}').code_point, 0xFFFD);
            for g in font.glyphs() {
                if g.has_outline() {
                    let [x, y, w, h] = g.atlas.map(u32::from);
                    assert!(x + w <= font.page_size[0] && y + h <= font.page_size[1]);
                    // The plane box spans the same texels as the atlas rect.
                    let pw = (g.plane[2] - g.plane[0]) * font.em_px;
                    let ph = (g.plane[3] - g.plane[1]) * font.em_px;
                    assert!((pw - w as f32).abs() < 1e-3 && (ph - h as f32).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn sans_kerns_and_mono_does_not() {
        let sans = Font::get(FontFace::Sans);
        assert!(sans.kerning_pairs() > 0);
        // A classic pair: "AV" closes up.
        assert!(sans.kerning('A' as u32, 'V' as u32) < 0.0);
        assert_eq!(sans.kerning(0x10_FFFF, 'A' as u32), 0.0);
        let mono = Font::get(FontFace::Mono);
        assert_eq!(mono.kerning('A' as u32, 'V' as u32), 0.0);
        // Monospaced: every Latin letter has the same advance.
        let a = mono.glyph('a').unwrap().advance;
        assert!(('A'..='z').all(|c| mono.glyph(c).is_none_or(|g| g.advance == a)));
    }

    #[test]
    fn pages_decode_at_their_stated_size() {
        for face in FontFace::ALL {
            let (rgba, w, h) = page_rgba(face);
            assert_eq!([w, h], Font::get(face).page_size);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
        }
    }

    #[test]
    fn bad_tables_are_errors_not_panics() {
        let good = FontFace::Sans.files().0;
        assert_eq!(Font::parse(&good[..10]).unwrap_err(), FontError::Truncated);
        assert_eq!(
            Font::parse(&good[..good.len() - 1]).unwrap_err(),
            FontError::Truncated
        );
        let mut bad = good.to_vec();
        bad[0] = b'X';
        assert_eq!(Font::parse(&bad).unwrap_err(), FontError::BadMagic);
        let mut bad = good.to_vec();
        bad[4] = 9;
        assert_eq!(
            Font::parse(&bad).unwrap_err(),
            FontError::UnsupportedVersion(9)
        );
        let mut bad = good.to_vec();
        // Glyph count u32 at offset 40: claim far more glyphs than exist.
        bad[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Font::parse(&bad).unwrap_err(), FontError::Truncated);
        assert!(decode_page(b"not a png").is_err());
    }
}
