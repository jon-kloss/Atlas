//! The bake against the committed fonts (#110): determinism, the committed
//! atlas is what the bake makes, and every baked glyph's field agrees with
//! its outline. Skips (passes with a note) when the fonts are absent.

use std::path::PathBuf;

use atlas_fontbake::{FONTS, GLYPH_LEN, HEADER_LEN, PAGE_SIZE, RANGE_PX, bake};
use fdsm_ttf_parser::ttf_parser::OutlineBuilder;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn font(file: &str) -> Option<Vec<u8>> {
    let path = root().join("assets/fonts").join(file);
    match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) => {
            println!("skipped: {} ({e})", path.display());
            None
        }
    }
}

#[test]
fn bake_is_deterministic_and_matches_the_committed_atlas() {
    for (file, name) in FONTS {
        let Some(bytes) = font(file) else { return };
        let a = bake(&bytes).unwrap();
        let b = bake(&bytes).unwrap();
        assert_eq!(a.png, b.png, "{name}: page differs between two bakes");
        assert_eq!(a.table, b.table, "{name}: table differs between two bakes");
        let out = root().join("crates/atlas-render/assets/text");
        let committed_table = std::fs::read(out.join(format!("{name}.atlasfont"))).unwrap();
        assert_eq!(a.table, committed_table, "{name}: re-bake the table");
        // The page is compared on the platform it was baked on: the field
        // goes through floating-point library functions (roots, cosines)
        // whose last bit may differ on another platform's maths library.
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let committed_png = std::fs::read(out.join(format!("{name}.png"))).unwrap();
            assert!(a.png == committed_png, "{name}: re-bake the page");
        }
        println!(
            "{name}: {} glyphs, {} kerning pairs, page {:.0}% full",
            a.glyphs,
            a.kern_pairs,
            a.fill * 100.0
        );
    }
}

/// Flattened outline in texel space of one glyph, y down.
struct Flatten {
    segs: Vec<[f64; 4]>,
    scale: f64,
    x0: f64,
    y1: f64,
    start: [f64; 2],
    last: [f64; 2],
}

impl Flatten {
    fn map(&self, x: f32, y: f32) -> [f64; 2] {
        [
            f64::from(x) * self.scale - self.x0,
            self.y1 - f64::from(y) * self.scale,
        ]
    }
    fn to(&mut self, p: [f64; 2]) {
        self.segs.push([self.last[0], self.last[1], p[0], p[1]]);
        self.last = p;
    }
}

impl OutlineBuilder for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.map(x, y);
        self.last = self.start;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.to(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.last, self.map(x1, y1), self.map(x, y));
        for i in 1..=16 {
            let t = f64::from(i) / 16.0;
            let u = 1.0 - t;
            self.to([
                u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0],
                u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1],
            ]);
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (
            self.last,
            self.map(x1, y1),
            self.map(x2, y2),
            self.map(x, y),
        );
        for i in 1..=16 {
            let t = f64::from(i) / 16.0;
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            self.to([
                k[0] * a[0] + k[1] * b[0] + k[2] * c[0] + k[3] * d[0],
                k[0] * a[1] + k[1] * b[1] + k[2] * c[1] + k[3] * d[1],
            ]);
        }
    }
    fn close(&mut self) {
        let s = self.start;
        if self.last != s {
            self.to(s);
        }
    }
}

/// Inside (non-zero winding) and distance to the outline of point `p`.
fn classify(segs: &[[f64; 4]], p: [f64; 2]) -> (bool, f64) {
    let mut winding = 0;
    let mut dist = f64::INFINITY;
    for &[x0, y0, x1, y1] in segs {
        if (y0 <= p[1]) != (y1 <= p[1]) {
            let x = x0 + (p[1] - y0) / (y1 - y0) * (x1 - x0);
            if x > p[0] {
                winding += if y1 > y0 { 1 } else { -1 };
            }
        }
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 {
            (((p[0] - x0) * dx + (p[1] - y0) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cy) = (x0 + t * dx - p[0], y0 + t * dy - p[1]);
        dist = dist.min((cx * cx + cy * cy).sqrt());
    }
    (winding != 0, dist)
}

/// Every baked glyph, upright: at each texel centre at least one texel from
/// the outline, the median of the colour channels and the true distance in
/// alpha both say inside exactly where the outline does. A flipped or
/// broken field fails here.
#[test]
fn every_baked_glyph_matches_its_outline() {
    for (file, _) in FONTS {
        let Some(bytes) = font(file) else { return };
        let baked = bake(&bytes).unwrap();
        let face = fdsm_ttf_parser::ttf_parser::Face::parse(&bytes, 0).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(&baked.png));
        let mut reader = decoder.read_info().unwrap();
        let mut page = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut page).unwrap();
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);

        let t = &baked.table;
        let count = u32::from_le_bytes(t[40..44].try_into().unwrap()) as usize;
        let em_px = f64::from(f32::from_le_bytes(t[8..12].try_into().unwrap()));
        let scale = em_px / f64::from(face.units_per_em());
        let mut checked = 0;
        let mut failures = Vec::new();
        for g in 0..count {
            let r = &t[HEADER_LEN + g * GLYPH_LEN..][..GLYPH_LEN];
            let cp = u32::from_le_bytes(r[0..4].try_into().unwrap());
            let id = fdsm_ttf_parser::ttf_parser::GlyphId(u16::from_le_bytes(
                r[4..6].try_into().unwrap(),
            ));
            let f = |i: usize| f64::from(f32::from_le_bytes(r[i..i + 4].try_into().unwrap()));
            let (left, top) = (f(12), f(24));
            let rect: Vec<u32> = (0..4)
                .map(|i| {
                    u32::from(u16::from_le_bytes(
                        r[28 + 2 * i..30 + 2 * i].try_into().unwrap(),
                    ))
                })
                .collect();
            if rect[2] == 0 {
                continue;
            }
            let mut flat = Flatten {
                segs: Vec::new(),
                scale,
                x0: (left * em_px).round(),
                y1: (top * em_px).round(),
                start: [0.0; 2],
                last: [0.0; 2],
            };
            if face.outline_glyph(id, &mut flat).is_none() {
                continue;
            }
            let mut wrong = Vec::new();
            for y in 0..rect[3] {
                for x in 0..rect[2] {
                    let (inside, dist) =
                        classify(&flat.segs, [f64::from(x) + 0.5, f64::from(y) + 0.5]);
                    if dist < 1.0 {
                        continue;
                    }
                    let i = (((rect[1] + y) * PAGE_SIZE + rect[0] + x) * 4) as usize;
                    let px = &page[i..i + 4];
                    let median = px[0].max(px[1]).min(px[0].min(px[1]).max(px[2]));
                    let sdf_in = px[3] > 127;
                    let msdf_in = median > 127;
                    // Beyond the field's range the true distance saturates.
                    if sdf_in != inside || (msdf_in != inside && dist < RANGE_PX * 2.0) {
                        wrong.push((x, y, inside, dist, [px[0], px[1], px[2], px[3]]));
                    }
                }
            }
            if !wrong.is_empty() {
                failures.push(format!("{file} U+{cp:04X}: {wrong:?}"));
            }
            checked += 1;
        }
        println!("{file}: {checked} glyphs checked texel by texel");
        assert!(
            failures.is_empty(),
            "texels disagree with the outline (x, y, inside, distance, rgba):\n{}",
            failures.join("\n")
        );
        assert!(checked > 300);
    }
}
