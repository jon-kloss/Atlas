//! The text pass, rendered offscreen (#110): glyph coverage against a
//! reference rasterised from the font outlines, orientation, the
//! replacement glyph, world anchors and the draw-call budget.
//!
//! Like `offscreen.rs`, skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1`.

mod common;

use atlas_render::text::{Font, FontFace, layout};
use atlas_render::{
    MapCamera, PhysicalSize, RenderError, RenderTarget, Renderer, RendererOptions, TextAlign,
    TextAnchor, TextItem,
};
use glam::{DVec2, DVec3, Vec2};

const W: u32 = 420;
const H: u32 = 140;

fn renderer_or_skip(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(w, h),
        RendererOptions::default(),
    ) {
        Ok(r) => {
            let info = r.adapter_info();
            println!("adapter: {} ({:?})", info.name, info.backend);
            Some(r)
        }
        Err(e @ (RenderError::NoAdapter(_) | RenderError::RequestDevice(_))) => {
            if std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1") {
                panic!("ATLAS_REQUIRE_ADAPTER=1 but no usable adapter: {e}");
            }
            println!("skipped: no adapter ({e})");
            None
        }
        Err(e) => panic!("renderer failed to start: {e}"),
    }
}

fn camera(w: u32, h: u32) -> MapCamera {
    let mut camera = MapCamera {
        target: DVec2::new(500_000.0, 500_000.0),
        distance: 60.0,
        heading: 0.0,
        tilt: 0.6,
        ..MapCamera::default()
    };
    camera.set_viewport(w, h);
    camera
}

fn srgb_to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Per-pixel text alpha, from a frame with white text and the same frame
/// without: the target blends in linear light, so
/// `with = a + (1 - a) * without`.
fn alpha_map(with: &[u8], without: &[u8]) -> Vec<f64> {
    with.as_chunks::<4>()
        .0
        .iter()
        .zip(without.as_chunks::<4>().0)
        .map(|(a, b)| {
            let mut sum = 0.0;
            for ch in 0..3 {
                let (t, g) = (srgb_to_linear(a[ch]), srgb_to_linear(b[ch]));
                sum += ((t - g) / (1.0 - g)).clamp(0.0, 1.0);
            }
            sum / 3.0
        })
        .collect()
}

fn white(text: &str, face: FontFace, at: Vec2, size: f32) -> TextItem {
    TextItem {
        face,
        color: [255, 255, 255, 255],
        halo: None,
        ..TextItem::new(text, TextAnchor::Screen(at), size)
    }
}

// ---- Reference coverage, rasterised from the TrueType outlines ----

/// Flattens one glyph outline (font units, y up) into line segments in
/// pixels (y down), pen origin at `origin`.
fn flatten(curves: &[ab_glyph::OutlineCurve], origin: [f64; 2], scale: f64) -> Vec<[f64; 4]> {
    use ab_glyph::OutlineCurve as C;
    let map = |p: ab_glyph::Point| {
        [
            origin[0] + f64::from(p.x) * scale,
            origin[1] - f64::from(p.y) * scale,
        ]
    };
    let mut segments = Vec::new();
    let mut push = |pts: &mut dyn Iterator<Item = [f64; 2]>, start: [f64; 2]| {
        let mut last = start;
        for p in pts {
            segments.push([last[0], last[1], p[0], p[1]]);
            last = p;
        }
    };
    for curve in curves {
        match *curve {
            C::Line(a, b) => push(&mut std::iter::once(map(b)), map(a)),
            C::Quad(a, b, c) => {
                let (a, b, c) = (map(a), map(b), map(c));
                push(
                    &mut (1..=32).map(|i| {
                        let t = f64::from(i) / 32.0;
                        let u = 1.0 - t;
                        [
                            u * u * a[0] + 2.0 * u * t * b[0] + t * t * c[0],
                            u * u * a[1] + 2.0 * u * t * b[1] + t * t * c[1],
                        ]
                    }),
                    a,
                );
            }
            C::Cubic(a, b, c, d) => {
                let (a, b, c, d) = (map(a), map(b), map(c), map(d));
                push(
                    &mut (1..=32).map(|i| {
                        let t = f64::from(i) / 32.0;
                        let u = 1.0 - t;
                        let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                        [
                            k[0] * a[0] + k[1] * b[0] + k[2] * c[0] + k[3] * d[0],
                            k[0] * a[1] + k[1] * b[1] + k[2] * c[1] + k[3] * d[1],
                        ]
                    }),
                    a,
                );
            }
        }
    }
    segments
}

fn font_bytes(face: FontFace) -> Vec<u8> {
    let name = match face {
        FontFace::Sans => "IBMPlexSans-Regular.ttf",
        FontFace::Mono => "IBMPlexMono-Regular.ttf",
    };
    let path = format!("{}/../../assets/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Outline segments (pixels, y down) of `text` laid out as the renderer
/// lays it out, pen origin at `at`.
fn outline_segments(face: FontFace, text: &str, at: Vec2, size: f32) -> Vec<[f64; 4]> {
    use ab_glyph::Font as _;
    let bytes = font_bytes(face);
    let outlines = ab_glyph::FontRef::try_from_slice(&bytes).unwrap();
    let font = Font::get(face);
    let scale = f64::from(size) / f64::from(outlines.units_per_em().unwrap());
    let mut segments = Vec::new();
    for q in layout(font, text, size) {
        let c = char::from_u32(q.code_point).unwrap();
        let glyph = font.glyph(c).unwrap();
        let pen = q.offset[0] - glyph.plane[0] * size;
        let outline = outlines.outline(outlines.glyph_id(c)).unwrap();
        segments.extend(flatten(
            &outline.curves,
            [f64::from(at.x + pen), f64::from(at.y)],
            scale,
        ));
    }
    segments
}

/// Area coverage of each pixel under non-zero winding: exact along x
/// (spans clipped to pixel columns), 32 sample rows per pixel along y.
fn rasterise(segments: &[[f64; 4]], w: u32, h: u32) -> Vec<f64> {
    const ROWS: u32 = 32;
    let mut cov = vec![0.0; (w * h) as usize];
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for row in 0..h * ROWS {
        let y = (f64::from(row) + 0.5) / f64::from(ROWS);
        crossings.clear();
        for &[x0, y0, x1, y1] in segments {
            if (y0 <= y) != (y1 <= y) {
                let t = (y - y0) / (y1 - y0);
                crossings.push((x0 + t * (x1 - x0), if y1 > y0 { 1 } else { -1 }));
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let line = (row / ROWS * w) as usize;
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            if winding == 0 {
                continue;
            }
            let (a, b) = (pair[0].0.max(0.0), pair[1].0.min(f64::from(w)));
            let mut x = a;
            while x < b {
                let col = x.floor();
                let next = (col + 1.0).min(b);
                cov[line + col as usize] += (next - x) / f64::from(ROWS);
                x = next;
            }
        }
    }
    cov
}

/// Sum and centroid of `map` over the pixel box `[x0, y0, x1, y1)`.
fn measure(map: &[f64], w: u32, b: [i32; 4]) -> (f64, DVec2) {
    let (mut sum, mut m) = (0.0, DVec2::ZERO);
    for y in b[1]..b[3] {
        for x in b[0]..b[2] {
            let v = map[(y as u32 * w + x as u32) as usize];
            sum += v;
            m += v * DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
        }
    }
    (sum, if sum > 0.0 { m / sum } else { DVec2::ZERO })
}

fn pixel_box(at: Vec2, q: &atlas_render::text::GlyphQuad) -> [i32; 4] {
    [
        (at.x + q.offset[0]).floor() as i32,
        (at.y + q.offset[1]).floor() as i32,
        (at.x + q.offset[0] + q.size[0]).ceil() as i32,
        (at.y + q.offset[1] + q.size[1]).ceil() as i32,
    ]
}

#[test]
fn glyph_coverage_matches_the_outline_at_16_and_64_px() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let camera = camera(W, H);
    let text = "Atlas 0123";
    let lines = [
        (16.0f32, Vec2::new(10.3, 28.0)),
        (64.0, Vec2::new(10.0, 112.0)),
    ];

    renderer.draw_text(&[]);
    assert_eq!(renderer.render(&camera, &[]).skipped, None);
    let without = renderer.read_pixels().unwrap();
    let items: Vec<TextItem> = lines
        .iter()
        .map(|&(size, at)| white(text, FontFace::Sans, at, size))
        .collect();
    renderer.draw_text(&items);
    let stats = renderer.render(&camera, &[]);
    assert_eq!(stats.skipped, None);
    assert_eq!(stats.text_draw_calls, 1, "one font, one draw");
    let per_line = layout(Font::get(FontFace::Sans), text, 16.0).len() as u32;
    assert_eq!(
        stats.glyphs,
        2 * per_line,
        "every glyph with an outline, both lines"
    );
    let with = renderer.read_pixels().unwrap();
    let alpha = alpha_map(&with, &without);

    let mut segments = Vec::new();
    for &(size, at) in &lines {
        segments.extend(outline_segments(FontFace::Sans, text, at, size));
    }
    let reference = rasterise(&segments, W, H);

    let font = Font::get(FontFace::Sans);
    for &(size, at) in &lines {
        let mut last_x = f64::NEG_INFINITY;
        for q in layout(font, text, size) {
            let b = pixel_box(at, &q);
            let (got, got_c) = measure(&alpha, W, b);
            let (want, want_c) = measure(&reference, W, b);
            let c = char::from_u32(q.code_point).unwrap();
            let err = (got - want).abs() / want;
            println!(
                "{size} px {c:?}: coverage {got:.2} vs {want:.2} ({:.2}%), centroid off by {:.3} px",
                err * 100.0,
                got_c.distance(want_c)
            );
            assert!(err <= 0.03, "{size} px {c:?}: coverage {got} vs {want}");
            // Upright and in place: the ink's centre matches the outline's
            // (an upside-down glyph moves it), and glyphs run left to right.
            let tolerance = f64::from(size) / 64.0;
            assert!(
                got_c.distance(want_c) <= tolerance,
                "{size} px {c:?}: centroid {got_c} vs {want_c}"
            );
            assert!(got_c.x > last_x, "left to right");
            last_x = got_c.x;
        }
    }
}

#[test]
fn unknown_characters_render_the_replacement_glyph() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let camera = camera(W, H);
    renderer.render(&camera, &[]);
    let without = renderer.read_pixels().unwrap();
    let at = Vec2::new(20.0, 80.0);
    for face in FontFace::ALL {
        renderer.draw_text(&[white("\u{4E2D}\u{1F600}\u{0}", face, at, 40.0)]);
        let stats = renderer.render(&camera, &[]);
        assert_eq!(stats.glyphs, 3, "{face:?}: every unknown character draws");
        let alpha = alpha_map(&renderer.read_pixels().unwrap(), &without);
        let quads = layout(Font::get(face), "\u{4E2D}", 40.0);
        assert_eq!(quads[0].code_point, 0xFFFD);
        let (ink, _) = measure(&alpha, W, pixel_box(at, &quads[0]));
        assert!(ink > 50.0, "{face:?}: replacement glyph has ink ({ink})");
    }
}

#[test]
fn sixty_labels_of_24_characters_take_at_most_two_draws() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let camera = camera(W, H);
    let items: Vec<TextItem> = (0..60)
        .map(|i| {
            let text = format!("src/module_{i:02}/file.rs...");
            assert_eq!(text.chars().count(), 24);
            let mut item = TextItem::new(
                text,
                TextAnchor::World(DVec3::new(
                    500_000.0 + f64::from(i % 10) * 3.0 - 15.0,
                    500_000.0 + f64::from(i / 10) * 3.0 - 9.0,
                    0.0,
                )),
                14.0,
            );
            item.face = if i % 2 == 0 {
                FontFace::Mono
            } else {
                FontFace::Sans
            };
            item.align = TextAlign::Center;
            item
        })
        .collect();
    renderer.draw_text(&items);
    let stats = renderer.render(&camera, &[]);
    assert_eq!(stats.skipped, None);
    assert!(
        stats.text_draw_calls <= 2,
        "{} text draws",
        stats.text_draw_calls
    );
    assert_eq!(stats.text_draw_calls, 2, "two fonts");
    assert_eq!(
        stats.draw_calls,
        1 + stats.text_draw_calls + stats.post_draw_calls,
        "ground plus text"
    );
    assert_eq!(stats.instances, 0, "glyphs are not building instances");
    assert_eq!(stats.glyphs as usize, renderer.text_glyphs());
    println!(
        "60 labels: {} glyphs, {} draws",
        stats.glyphs, stats.text_draw_calls
    );
}

#[test]
fn world_anchors_follow_the_camera_and_hide_behind_it() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let camera = camera(W, H);
    renderer.render(&camera, &[]);
    let without = renderer.read_pixels().unwrap();
    let world = DVec3::new(500_004.0, 500_001.0, 0.0);
    let mut item = white("H", FontFace::Sans, Vec2::ZERO, 32.0);
    item.anchor = TextAnchor::World(world);
    item.align = TextAlign::Center;
    renderer.draw_text(std::slice::from_ref(&item));
    renderer.render(&camera, &[]);
    let alpha = alpha_map(&renderer.read_pixels().unwrap(), &without);
    let (ink, centre) = measure(&alpha, W, [0, 0, W as i32, H as i32]);
    let px = camera.project(world).unwrap();
    assert!(ink > 20.0);
    // Centred on the anchor horizontally; above the baseline vertically.
    assert!((centre.x - px.x).abs() < 1.5, "{centre} vs anchor {px}");
    assert!(
        centre.y < px.y && centre.y > px.y - 32.0,
        "{centre} vs {px}"
    );

    // The text scale grows it about the anchor.
    renderer.set_text_scale(2.0);
    renderer.render(&camera, &[]);
    let alpha2 = alpha_map(&renderer.read_pixels().unwrap(), &without);
    let (ink2, centre2) = measure(&alpha2, W, [0, 0, W as i32, H as i32]);
    let ratio = ink2 / ink;
    assert!((3.6..4.4).contains(&ratio), "ink ratio {ratio} at scale 2");
    assert!((centre2.x - px.x).abs() < 1.5);
    renderer.set_text_scale(1.0);

    // Behind the eye: nothing drawn, no panic.
    let eye = camera.eye();
    let behind = eye + (eye - camera.target.extend(0.0)) * 2.0;
    item.anchor = TextAnchor::World(behind);
    renderer.draw_text(&[item]);
    renderer.render(&camera, &[]);
    let alpha3 = alpha_map(&renderer.read_pixels().unwrap(), &without);
    let (ink3, _) = measure(&alpha3, W, [0, 0, W as i32, H as i32]);
    assert!(ink3 < 0.5, "text behind the eye drew {ink3}");
}

#[test]
fn halo_darkens_around_the_glyph_over_a_light_frame() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(96, 64) else {
        return;
    };
    let camera = camera(96, 64);
    let mut item = TextItem::new("I", TextAnchor::Screen(Vec2::new(40.0, 50.0)), 48.0);
    item.color = [255, 255, 255, 255];
    item.halo = Some([0, 0, 0, 255]);
    renderer.render(&camera, &[]);
    let without = renderer.read_pixels().unwrap();
    renderer.draw_text(&[item]);
    renderer.render(&camera, &[]);
    let with = renderer.read_pixels().unwrap();
    // Some pixel next to the stem is darker than the ground: the halo.
    let darker = with
        .as_chunks::<4>()
        .0
        .iter()
        .zip(without.as_chunks::<4>().0)
        .filter(|(a, b)| {
            u16::from(a[0]) + u16::from(a[1]) + u16::from(a[2]) + 6
                < u16::from(b[0]) + u16::from(b[1]) + u16::from(b[2])
        })
        .count();
    assert!(darker > 0, "no halo pixels");
}
