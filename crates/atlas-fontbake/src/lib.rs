//! Bakes a multi-channel signed distance field text atlas from a TrueType
//! font (SDD 18.5 "Labels", #110).
//!
//! Each texel holds a multi-channel field in red, green and blue (their
//! median keeps corners sharp when text is drawn large) and the true signed
//! distance in alpha (which keeps thin stems their area when text is drawn
//! small): an MTSDF, made with `fdsm`.
//!
//! One bake gives two files per font, committed under
//! `crates/atlas-render/assets/text/`:
//!
//! - `<name>.png`: one RGBA page, [`PAGE_SIZE`] square. Each glyph's distance
//!   field sits upright (row 0 is the top of the page), with the outline at
//!   0.5 and [`RANGE_PX`] texels of distance across 0 to 1.
//! - `<name>.atlasfont`: the metrics table, little-endian, laid out as
//!   [`FORMAT`] describes.
//!
//! The bake is deterministic: the same font bytes give the same output bytes
//! (fixed glyph order, fixed edge-colouring seed, single thread, fixed PNG
//! settings).

use std::collections::BTreeMap;
use std::fmt;

use fdsm::bezier::scanline::FillRule;
use fdsm::correct_error::{ErrorCorrectionConfig, correct_error_mtsdf};
use fdsm::generate::generate_mtsdf;
use fdsm::render::correct_sign_mtsdf;
use fdsm::shape::Shape;
use fdsm::transform::Transform;
use fdsm_ttf_parser::ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use fdsm_ttf_parser::ttf_parser::{Face, GlyphId, Tag};
use image::{ImageBuffer, Rgba};
use nalgebra::{Affine2, Matrix3};

/// Texels per em in the atlas.
pub const EM_PX: f64 = 40.0;
/// Distance range in texels: the field spans `-RANGE_PX / 2` to
/// `+RANGE_PX / 2` texels around the outline.
pub const RANGE_PX: f64 = 4.0;
/// Empty texels around each glyph's outline box, on every side. At least
/// `RANGE_PX / 2` so the field fades out inside the glyph's own rectangle.
pub const PAD_PX: i32 = 3;
/// Width and height of the one atlas page per font.
pub const PAGE_SIZE: u32 = 1024;
/// Empty texels between packed glyph rectangles, so linear filtering never
/// reads a neighbour.
pub const GAP_PX: u32 = 1;
/// See `clash_to_true_distance`: how far from the edge, in texels, a
/// disagreement between the channels and the true distance is corrected.
pub const CLASH_TEXELS: f64 = 0.5;
/// Edge-colouring corner threshold (sine of the angle) and seed, as in the
/// `fdsm` documentation. Fixed so the bake is deterministic.
const CORNER_SIN: f64 = 0.03;
const COLOR_SEED: u64 = 69_441_337_420;

/// Format version written in the header.
pub const VERSION: u32 = 1;
/// Magic bytes at the start of a `.atlasfont` file.
pub const MAGIC: [u8; 4] = *b"ATLF";
/// Header, glyph record and kerning record sizes in bytes.
pub const HEADER_LEN: usize = 48;
pub const GLYPH_LEN: usize = 36;
pub const KERN_LEN: usize = 12;

/// The `.atlasfont` layout (little-endian), for readers.
pub const FORMAT: &str = "\
header, 48 bytes:
  magic b\"ATLF\", version u32,
  em_px f32 (texels per em), range_px f32 (distance range in texels),
  ascender f32, descender f32, line_gap f32 (em, y up, descender negative),
  page_width u32, page_height u32, page_count u32,
  glyph_count u32, kern_count u32
glyph record, 36 bytes, sorted by code point:
  code_point u32, glyph_id u16, page u16, advance f32 (em),
  plane left, bottom, right, top f32 (em, y up from the baseline),
  atlas x, y, width, height u16 (texels, y down from the top of the page;
  width 0 for a glyph with no outline, such as space)
kerning record, 12 bytes, sorted by (left, right):
  left u32, right u32 (code points), x_advance f32 (em, added to left's advance)";

/// Code points baked when the font has them: Basic Latin, Latin-1
/// Supplement, Latin Extended-A, General Punctuation, Arrows, Box Drawing,
/// Geometric Shapes, and U+FFFD, which stands in for anything else.
pub const GLYPH_RANGES: &[(u32, u32)] = &[
    (0x0020, 0x007E),
    (0x00A0, 0x00FF),
    (0x0100, 0x017F),
    (0x2000, 0x206F),
    (0x2190, 0x21FF),
    (0x2500, 0x257F),
    (0x25A0, 0x25FF),
    (0xFFFD, 0xFFFD),
];

/// The replacement character, drawn for any character the atlas lacks.
pub const REPLACEMENT: u32 = 0xFFFD;

/// The fonts baked: file under `assets/fonts/`, output name.
pub const FONTS: [(&str, &str); 2] = [
    ("IBMPlexSans-Regular.ttf", "plex-sans"),
    ("IBMPlexMono-Regular.ttf", "plex-mono"),
];

/// Why a bake failed.
#[derive(Debug)]
pub enum BakeError {
    /// The font bytes do not parse.
    Parse(fdsm_ttf_parser::ttf_parser::FaceParsingError),
    /// The font has no U+FFFD, which the renderer needs.
    NoReplacement,
    /// The glyphs do not fit one page.
    PageFull { placed: usize, total: usize },
    /// PNG encoding failed.
    Png(png::EncodingError),
}

impl fmt::Display for BakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "font does not parse: {e}"),
            Self::NoReplacement => f.write_str("font has no U+FFFD replacement glyph"),
            Self::PageFull { placed, total } => write!(
                f,
                "only {placed} of {total} glyphs fit one {PAGE_SIZE}x{PAGE_SIZE} page"
            ),
            Self::Png(e) => write!(f, "PNG encoding failed: {e}"),
        }
    }
}

impl std::error::Error for BakeError {}

/// One baked font.
#[derive(Debug)]
pub struct Baked {
    /// The page, PNG-encoded RGBA.
    pub png: Vec<u8>,
    /// The `.atlasfont` metrics table.
    pub table: Vec<u8>,
    /// Glyphs written (code points, outline or not).
    pub glyphs: usize,
    /// Glyphs with an outline, packed on the page.
    pub packed: usize,
    /// Kerning pairs written.
    pub kern_pairs: usize,
    /// Fraction of the page area covered by packed rectangles.
    pub fill: f64,
}

/// A glyph's metrics before packing.
#[derive(Clone, Debug)]
struct Glyph {
    code_point: u32,
    id: GlyphId,
    advance: f32,
    /// Texel box of the field, y up: x0, y0, x1, y1 (pad included).
    texels: Option<[i32; 4]>,
    /// Atlas rectangle once packed: x, y, w, h.
    rect: [u16; 4],
}

/// Bakes `font` (TrueType bytes).
pub fn bake(font: &[u8]) -> Result<Baked, BakeError> {
    let face = Face::parse(font, 0).map_err(BakeError::Parse)?;
    let upem = f64::from(face.units_per_em());
    let scale = EM_PX / upem;

    let mut glyphs = Vec::new();
    for &(lo, hi) in GLYPH_RANGES {
        for cp in lo..=hi {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            let Some(id) = face.glyph_index(c) else {
                continue;
            };
            let advance = f64::from(face.glyph_hor_advance(id).unwrap_or(0)) / upem;
            let texels = face.glyph_bounding_box(id).and_then(|b| {
                (b.x_max > b.x_min && b.y_max > b.y_min).then(|| {
                    [
                        (f64::from(b.x_min) * scale).floor() as i32 - PAD_PX,
                        (f64::from(b.y_min) * scale).floor() as i32 - PAD_PX,
                        (f64::from(b.x_max) * scale).ceil() as i32 + PAD_PX,
                        (f64::from(b.y_max) * scale).ceil() as i32 + PAD_PX,
                    ]
                })
            });
            glyphs.push(Glyph {
                code_point: cp,
                id,
                advance: advance as f32,
                texels,
                rect: [0; 4],
            });
        }
    }
    if !glyphs.iter().any(|g| g.code_point == REPLACEMENT) {
        return Err(BakeError::NoReplacement);
    }

    let sizes: Vec<Option<(u32, u32)>> = glyphs
        .iter()
        .map(|g| {
            g.texels
                .map(|[x0, y0, x1, y1]| ((x1 - x0) as u32, (y1 - y0) as u32))
        })
        .collect();
    let placed = pack_shelves(&sizes, PAGE_SIZE, PAGE_SIZE, GAP_PX);
    let total = sizes.iter().flatten().count();
    let packed = placed.iter().flatten().count();
    if packed != total {
        return Err(BakeError::PageFull {
            placed: packed,
            total,
        });
    }

    let mut page = vec![0u8; (PAGE_SIZE * PAGE_SIZE * 4) as usize];
    let mut area = 0u64;
    for (g, pos) in glyphs.iter_mut().zip(&placed) {
        let (Some([x0, y0, x1, y1]), Some((px, py))) = (g.texels, *pos) else {
            continue;
        };
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        g.rect = [px as u16, py as u16, w as u16, h as u16];
        area += u64::from(w * h);
        let field = glyph_field(&face, g.id, scale, x0, y1, w, h);
        for row in 0..h {
            for col in 0..w {
                let src = ((row * w + col) * 4) as usize;
                let dst = (((py + row) * PAGE_SIZE + px + col) * 4) as usize;
                page[dst..dst + 4].copy_from_slice(&field[src..src + 4]);
            }
        }
    }

    let kerning = kern_pairs(&face, &glyphs, upem);
    let table = write_table(&face, upem, &glyphs, &kerning);
    let png = encode_png(&page, PAGE_SIZE, PAGE_SIZE).map_err(BakeError::Png)?;
    Ok(Baked {
        png,
        table,
        glyphs: glyphs.len(),
        packed,
        kern_pairs: kerning.len(),
        fill: area as f64 / f64::from(PAGE_SIZE * PAGE_SIZE),
    })
}

/// The field of one glyph, `w` by `h` RGBA bytes, row 0 at the top. `x0` and
/// `y1` are the left and top of the texel box (y up).
fn glyph_field(face: &Face, id: GlyphId, scale: f64, x0: i32, y1: i32, w: u32, h: u32) -> Vec<u8> {
    let Some(mut shape) = fdsm_ttf_parser::load_shape_from_face(face, id) else {
        // A bounding box but no outline: an empty field (all outside).
        return vec![0; (w * h * 4) as usize];
    };
    // Font units to texels, flipping y so row 0 is the top of the glyph:
    // fdsm samples texel centres at (x + 0.5, y + 0.5) in the shape's own
    // coordinates, with y growing down the image.
    let transform = Affine2::from_matrix_unchecked(Matrix3::new(
        scale,
        0.0,
        -f64::from(x0),
        0.0,
        -scale,
        f64::from(y1),
        0.0,
        0.0,
        1.0,
    ));
    shape.transform(&transform);
    let colored = Shape::edge_coloring_simple(shape, CORNER_SIN, COLOR_SEED);
    let prepared = colored.prepare();
    let mut field: ImageBuffer<Rgba<f32>, Vec<f32>> = ImageBuffer::new(w, h);
    generate_mtsdf(&prepared, RANGE_PX, &mut field);
    correct_error_mtsdf(
        &mut field,
        &colored,
        &prepared,
        RANGE_PX,
        &ErrorCorrectionConfig::default(),
    );
    correct_sign_mtsdf(&mut field, &prepared, FillRule::Nonzero);
    let mut raw = field.into_raw();
    clash_to_true_distance(&mut raw);
    raw.into_iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

/// Where the colour channels' median and the true distance in alpha
/// disagree about inside and outside, and the true distance is clearly
/// away from the edge (more than [`CLASH_TEXELS`]), the texel's colour
/// channels take the true distance. `fdsm` leaves a few such texels at sharp
/// corners (arrow heads); drawn large, each would show as a stray dot.
fn clash_to_true_distance(rgba: &mut [f32]) {
    let margin = (CLASH_TEXELS / RANGE_PX) as f32;
    for px in rgba.as_chunks_mut::<4>().0 {
        let median = px[0].min(px[1]).max(px[0].max(px[1]).min(px[2]));
        let sdf = px[3];
        if (median >= 0.5) != (sdf >= 0.5) && (sdf - 0.5).abs() > margin {
            px[0] = sdf;
            px[1] = sdf;
            px[2] = sdf;
        }
    }
}

/// Shelf packing, written by hand: rectangles in order of decreasing
/// height (then input order), left to right along a shelf, a new shelf when
/// the row is full. Returns each rectangle's top-left corner, `None` for a
/// `None` size or a rectangle that did not fit.
#[must_use]
pub fn pack_shelves(
    sizes: &[Option<(u32, u32)>],
    page_w: u32,
    page_h: u32,
    gap: u32,
) -> Vec<Option<(u32, u32)>> {
    let mut order: Vec<usize> = (0..sizes.len()).filter(|&i| sizes[i].is_some()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(sizes[i].map_or(0, |s| s.1)), i));
    let mut out = vec![None; sizes.len()];
    let (mut x, mut y, mut shelf_h) = (0u32, 0u32, 0u32);
    for i in order {
        let Some((w, h)) = sizes[i] else { continue };
        if w > page_w {
            continue;
        }
        if x + w > page_w {
            y += shelf_h + gap;
            x = 0;
            shelf_h = 0;
        }
        if y + h > page_h {
            continue;
        }
        out[i] = Some((x, y));
        x += w + gap;
        shelf_h = shelf_h.max(h);
    }
    out
}

/// Pair kerning between baked glyphs, in em, from the GPOS `kern` feature
/// (pair adjustment lookups, formats 1 and 2, first advance only). Within a
/// lookup the first subtable that covers a pair wins; distinct lookups add
/// up (the `kern` features of every script are taken together, lookups
/// counted once: the baked set is Latin and symbols only). The legacy `kern`
/// table is read only when GPOS gives no pair. Zero adjustments are left
/// out. Sorted by (left, right) code point.
fn kern_pairs(face: &Face, glyphs: &[Glyph], upem: f64) -> Vec<(u32, u32, f32)> {
    let mut pairs: BTreeMap<(u32, u32), i32> = BTreeMap::new();
    let drawn: Vec<&Glyph> = glyphs.iter().filter(|g| g.code_point >= 0x21).collect();

    if let Some(gpos) = face.tables().gpos {
        let kern_tag = Tag::from_bytes(b"kern");
        let mut lookups: Vec<u16> = Vec::new();
        for feature in gpos.features {
            if feature.tag == kern_tag {
                lookups.extend(feature.lookup_indices);
            }
        }
        lookups.sort_unstable();
        lookups.dedup();
        for index in lookups {
            let Some(lookup) = gpos.lookups.get(index) else {
                continue;
            };
            let subtables: Vec<PairAdjustment> = lookup
                .subtables
                .into_iter::<PositioningSubtable>()
                .filter_map(|s| match s {
                    PositioningSubtable::Pair(p) => Some(p),
                    _ => None,
                })
                .collect();
            if subtables.is_empty() {
                continue;
            }
            for a in &drawn {
                for b in &drawn {
                    if let Some(v) = subtables.iter().find_map(|p| pair_value(p, a.id, b.id)) {
                        *pairs.entry((a.code_point, b.code_point)).or_default() += i32::from(v);
                    }
                }
            }
        }
    }
    // The legacy table only when GPOS kerns nothing, as shapers do: never
    // both, which would close pairs up twice.
    if pairs.is_empty()
        && let Some(kern) = face.tables().kern
    {
        for sub in kern.subtables {
            if !sub.horizontal || sub.variable {
                continue;
            }
            for a in &drawn {
                for b in &drawn {
                    if let Some(v) = sub.glyphs_kerning(a.id, b.id) {
                        *pairs.entry((a.code_point, b.code_point)).or_default() += i32::from(v);
                    }
                }
            }
        }
    }
    pairs
        .into_iter()
        .filter(|&(_, v)| v != 0)
        .map(|((l, r), v)| (l, r, (f64::from(v) / upem) as f32))
        .collect()
}

fn pair_value(p: &PairAdjustment, a: GlyphId, b: GlyphId) -> Option<i16> {
    match p {
        PairAdjustment::Format1 { coverage, sets } => {
            let set = sets.get(coverage.get(a)?)?;
            set.get(b).map(|(first, _)| first.x_advance)
        }
        PairAdjustment::Format2 {
            coverage,
            classes,
            matrix,
        } => {
            coverage.get(a)?;
            let pair = (classes.0.get(a), classes.1.get(b));
            matrix.get(pair).map(|(first, _)| first.x_advance)
        }
    }
}

fn write_table(face: &Face, upem: f64, glyphs: &[Glyph], kerning: &[(u32, u32, f32)]) -> Vec<u8> {
    let em = |v: f64| (v / upem) as f32;
    let mut out =
        Vec::with_capacity(HEADER_LEN + glyphs.len() * GLYPH_LEN + kerning.len() * KERN_LEN);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(EM_PX as f32).to_le_bytes());
    out.extend_from_slice(&(RANGE_PX as f32).to_le_bytes());
    out.extend_from_slice(&em(f64::from(face.ascender())).to_le_bytes());
    out.extend_from_slice(&em(f64::from(face.descender())).to_le_bytes());
    out.extend_from_slice(&em(f64::from(face.line_gap())).to_le_bytes());
    out.extend_from_slice(&PAGE_SIZE.to_le_bytes());
    out.extend_from_slice(&PAGE_SIZE.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(glyphs.len() as u32).to_le_bytes());
    out.extend_from_slice(&(kerning.len() as u32).to_le_bytes());
    debug_assert_eq!(out.len(), HEADER_LEN);

    let mut sorted: Vec<&Glyph> = glyphs.iter().collect();
    sorted.sort_by_key(|g| g.code_point);
    for g in sorted {
        out.extend_from_slice(&g.code_point.to_le_bytes());
        out.extend_from_slice(&g.id.0.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&g.advance.to_le_bytes());
        let plane = g.texels.map_or([0.0; 4], |[x0, y0, x1, y1]| {
            [x0, y0, x1, y1].map(|t| (f64::from(t) / EM_PX) as f32)
        });
        for v in plane {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in g.rect {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    for &(l, r, v) in kerning {
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_png(rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgb)?;
        writer.finish()?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_place_tallest_first_without_overlap() {
        let sizes = [
            Some((10, 5)),
            None,
            Some((4, 9)),
            Some((8, 9)),
            Some((7, 3)),
        ];
        let placed = pack_shelves(&sizes, 16, 32, 1);
        assert_eq!(placed[1], None);
        // Height 9 first, in input order: (4,9) then (8,9) on shelf 0.
        assert_eq!(placed[2], Some((0, 0)));
        assert_eq!(placed[3], Some((5, 0)));
        // (10,5) does not fit after x = 14: new shelf at y = 10.
        assert_eq!(placed[0], Some((0, 10)));
        // (7,3) does not fit after x = 11 either: next shelf at y = 16.
        assert_eq!(placed[4], Some((0, 16)));
        let rects: Vec<[u32; 4]> = sizes
            .iter()
            .zip(&placed)
            .filter_map(|(s, p)| Some((s.as_ref()?, p.as_ref()?)))
            .map(|(&(w, h), &(x, y))| [x, y, w, h])
            .collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn clashing_texels_take_the_true_distance() {
        // Median 0.6 (inside), true distance 0.1 (well outside): corrected.
        // Median 0.6, true distance 0.45 (near the edge): kept.
        let mut px = [0.6, 0.6, 0.2, 0.1, 0.6, 0.6, 0.2, 0.45, 0.9, 0.9, 0.9, 0.9];
        clash_to_true_distance(&mut px);
        assert_eq!(
            px,
            [0.1, 0.1, 0.1, 0.1, 0.6, 0.6, 0.2, 0.45, 0.9, 0.9, 0.9, 0.9]
        );
    }

    #[test]
    fn shelves_report_what_does_not_fit() {
        let placed = pack_shelves(&[Some((8, 8)), Some((8, 8)), Some((20, 2))], 10, 10, 1);
        assert_eq!(placed, vec![Some((0, 0)), None, None]);
    }
}
