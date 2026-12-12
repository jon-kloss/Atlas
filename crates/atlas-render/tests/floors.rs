//! Facade floors (#107) on a real adapter: bands from a hand-built strip at
//! the right rows, top band first; lit bands brighter and restored by a
//! table write; floors off draws exactly the plain image; a 255-band strip
//! under a pixel per band fades instead of shimmering; the table texture
//! grows across rows, and across 2048 rows, keeping what it held.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. A software
//! adapter (Mesa lavapipe) is enough; nothing is timed.

mod common;

use atlas_render::{
    BatchFade, Bloom, BuildingBatch, BuildingInstance, MapCamera, MapRenderer, PhysicalSize,
    RenderError, RenderQuality, RenderTarget, Renderer, RendererOptions, Shape, Theme, pack_rgba,
};
use atlas_scene::floors::{CLASS_BREAK, LIT, MAX_FLOORS, pack};
use atlas_scene::{DiffBatch, SceneDiff};
use glam::{DVec2, DVec3};

const W: u32 = 256;
const H: u32 = 256;

/// Plot side and height of the test tower, cells.
const FOOTPRINT: f32 = 10.0;
const HEIGHT: f32 = 20.0;
/// The wall faces south; its plane, after the 12% inset.
const WALL_Y: f64 = 0.12 * FOOTPRINT as f64;
const WALL_X: f64 = FOOTPRINT as f64 / 2.0;

/// Where the four-band strip sits in the table (any non-zero offset).
const OFFSET: u32 = 4100;

fn renderer_or_skip() -> Option<Renderer> {
    renderer_at_or_skip(RendererOptions::default())
}

fn renderer_at_or_skip(options: RendererOptions) -> Option<Renderer> {
    match Renderer::new_blocking(RenderTarget::Offscreen, PhysicalSize::new(W, H), options) {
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

/// Words of a strip whose bands take `shares` of the height, top first.
fn strip_words(shares: &[f64], flags: &[u32]) -> Vec<u32> {
    let mut acc = 0.0;
    shares
        .iter()
        .enumerate()
        .map(|(i, s)| {
            acc += s;
            let end = if i + 1 == shares.len() {
                65535
            } else {
                (acc * 65535.0).round() as u32
            };
            pack(end, flags.get(i).copied().unwrap_or(0))
        })
        .collect()
}

fn strip_ref(offset: u32, count: usize) -> u32 {
    offset << 8 | count as u32
}

/// One grey tower with `strip`, a camera looking north at its south wall
/// from `distance`.
fn tower(renderer: &mut Renderer, strip: u32, distance: f64) -> (MapCamera, Vec<BuildingBatch>) {
    building(renderer, Shape::Tower, strip, distance)
}

/// One grey building of `shape`, otherwise as [`tower`].
fn building(
    renderer: &mut Renderer,
    shape: Shape,
    strip: u32,
    distance: f64,
) -> (MapCamera, Vec<BuildingBatch>) {
    coloured(
        renderer,
        shape,
        pack_rgba(120, 130, 150, 255),
        strip,
        distance,
    )
}

/// One building of `shape` in `color`, otherwise as [`tower`].
fn coloured(
    renderer: &mut Renderer,
    shape: Shape,
    color: u32,
    strip: u32,
    distance: f64,
) -> (MapCamera, Vec<BuildingBatch>) {
    let buffer = renderer.upload_instances(&[BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: FOOTPRINT,
        height_a: HEIGHT,
        height_b: HEIGHT,
        color_a: color,
        color_b: color,
        flags: BuildingInstance::flags_for(shape, 0),
        strip,
        id: 1,
    }]);
    let batches = vec![BuildingBatch {
        buffer,
        origin: DVec3::ZERO,
        instances: 0..1,
        shape,
        fade: BatchFade::Solid,
    }];
    let mut camera = MapCamera {
        target: DVec2::new(WALL_X, 12.0 * distance / 60.0),
        distance,
        heading: 0.0,
        tilt: 70f64.to_radians(),
        ..MapCamera::default()
    };
    camera.set_viewport(W, H);
    (camera, batches)
}

fn draw(renderer: &mut Renderer, camera: &MapCamera, batches: &[BuildingBatch]) -> Vec<u8> {
    let stats = renderer.render(camera, batches);
    assert_eq!(stats.skipped, None);
    renderer.read_pixels().expect("read back")
}

fn luma(pixels: &[u8], x: usize, y: usize) -> f64 {
    let i = (y * W as usize + x) * 4;
    0.2126 * f64::from(pixels[i])
        + 0.7152 * f64::from(pixels[i + 1])
        + 0.0722 * f64::from(pixels[i + 2])
}

/// Screen row of the wall's centre line at share `v` of the height from the
/// top.
fn row_at(camera: &MapCamera, v: f64) -> f64 {
    row_at_eave(camera, f64::from(HEIGHT), v)
}

/// [`row_at`] for a facade `eave` cells high.
fn row_at_eave(camera: &MapCamera, eave: f64, v: f64) -> f64 {
    let z = eave * (1.0 - v);
    camera
        .project(DVec3::new(WALL_X, WALL_Y, z))
        .expect("wall in front of the camera")
        .y
}

fn wall_column(camera: &MapCamera) -> usize {
    let p = camera
        .project(DVec3::new(WALL_X, WALL_Y, f64::from(HEIGHT) / 2.0))
        .unwrap();
    assert!(p.x > 0.0 && p.x < f64::from(W) && p.y > 0.0 && p.y < f64::from(H));
    p.x as usize
}

/// Eave height of the test building: a hall's walls stop below its roof
/// rise (a quarter of the inset side).
fn eave(shape: Shape) -> f64 {
    let h = f64::from(HEIGHT);
    if shape == Shape::Hall {
        h - (0.25 * 0.76 * f64::from(FOOTPRINT)).min(0.5 * h)
    } else {
        h
    }
}

#[test]
fn four_floors_show_boundaries_at_their_rows_top_first() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    for shape in [Shape::Tower, Shape::Hall] {
        for theme in [Theme::night(), Theme::blueprint()] {
            println!("{shape:?}, {:?}", theme.style);
            renderer.set_theme(&theme);
            check_boundaries(&mut renderer, shape);
        }
    }
}

fn check_boundaries(renderer: &mut Renderer, shape: Shape) {
    let words = strip_words(&[0.1, 0.2, 0.3, 0.4], &[]);
    renderer.write_floors(OFFSET, &words);
    let (camera, batches) = building(renderer, shape, strip_ref(OFFSET, 4), 60.0);
    renderer.set_floors_factor(1.0);
    let px = draw(renderer, &camera, &batches);
    let x = wall_column(&camera);
    let (top, bottom) = (
        row_at_eave(&camera, eave(shape), 0.0),
        row_at_eave(&camera, eave(shape), 1.0),
    );
    println!("wall rows {top:.1} to {bottom:.1} at column {x}");
    assert!(bottom - top > 100.0, "the wall should be tall on screen");

    for v in [0.1, 0.3, 0.6] {
        let y = row_at_eave(&camera, eave(shape), v);
        // The darkest row near the boundary is the line, just below it.
        let rows = (y as usize - 4)..=(y as usize + 4);
        let darkest = rows
            .clone()
            .min_by(|&a, &b| luma(&px, x, a).total_cmp(&luma(&px, x, b)))
            .unwrap();
        let band = luma(&px, x, (y + 6.0) as usize);
        let line = luma(&px, x, darkest);
        println!(
            "boundary {v}: projected row {y:.2}, line row {darkest}, luma {line:.1} vs band {band:.1}"
        );
        assert!(
            (darkest as f64 + 0.5 - y).abs() <= 1.5,
            "boundary at {v} drawn at row {darkest}, expected {y:.2}"
        );
        assert!(
            line < band * 0.85,
            "the line should be darker than the band"
        );
    }
    // Bottom-first would put boundaries at 0.4, 0.7 and 0.9: none there.
    for v in [0.4, 0.7, 0.9] {
        let y = row_at_eave(&camera, eave(shape), v) as usize;
        let around: Vec<f64> = (y - 2..=y + 2).map(|r| luma(&px, x, r)).collect();
        let (lo, hi) = around
            .iter()
            .fold((f64::MAX, 0f64), |(a, b), &l| (a.min(l), b.max(l)));
        assert!(hi - lo < 3.0, "no boundary expected at {v}: {around:?}");
    }
}

/// The eight district colours (`atlas_scene::data`, Okabe-Ito) and the
/// grey of the other tests.
const FACADE_COLOURS: [[u8; 3]; 9] = [
    [0xE6, 0x9F, 0x00],
    [0x56, 0xB4, 0xE9],
    [0x00, 0x9E, 0x73],
    [0xF0, 0xE4, 0x42],
    [0x00, 0x72, 0xB2],
    [0xD5, 0x5E, 0x00],
    [0xCC, 0x79, 0xA7],
    [0x9A, 0xA3, 0xB2],
    [120, 130, 150],
];

/// Bug #220: band lines must stay visible on the darkest facade, the wall
/// the sun does not reach, in both themes and every district colour. The
/// line's output luma over its band's is at most `NORMAL_RATIO` (class
/// lines `CLASS_RATIO`), and the line is at least `MIN_STEP` sRGB levels
/// darker, so a tone curve that crushes Night's dark glass fails here.
/// Measured on lavapipe at the time of writing: Night ratios 0.60 to 0.66
/// (class 0.37 to 0.44), steps 15.5 and up; Blueprint 0.69 (class 0.16 to
/// 0.21). Checked at both render qualities (HDR with 4x MSAA, and LDR
/// without); the samples lie inside the wall, away from polygon edges.
const NORMAL_RATIO: f64 = 0.75;
const CLASS_RATIO: f64 = 0.55;
const MIN_STEP: f64 = 10.0;

#[test]
fn band_lines_keep_their_contrast_on_the_unlit_wall_in_both_themes() {
    let _gpu = common::gpu_lock();
    let mut failures = Vec::new();
    for quality in [RenderQuality::HIGH, RenderQuality::LOW] {
        let Some(mut renderer) = renderer_at_or_skip(RendererOptions {
            quality,
            ..RendererOptions::default()
        }) else {
            return;
        };
        println!("quality {:?}", renderer.quality());
        check_band_contrast(&mut renderer, &mut failures);
    }
    assert!(failures.is_empty(), "band lines too faint: {failures:#?}");
}

/// The checks of [`band_lines_keep_their_contrast_on_the_unlit_wall_in_both_themes`]
/// on one renderer; failures are collected in `failures`.
fn check_band_contrast(renderer: &mut Renderer, failures: &mut Vec<String>) {
    // Boundaries at 0.25 (above a class: heavy), 0.5 and 0.75 (normal).
    let words = strip_words(&[0.25, 0.25, 0.25, 0.25], &[0, CLASS_BREAK, 0, 0]);
    renderer.write_floors(OFFSET, &words);
    for theme in [Theme::night(), Theme::blueprint()] {
        renderer.set_theme(&theme);
        for [r, g, b] in FACADE_COLOURS {
            let (camera, batches) = coloured(
                renderer,
                Shape::Tower,
                pack_rgba(r, g, b, 255),
                strip_ref(OFFSET, 4),
                60.0,
            );
            renderer.set_floors_factor(1.0);
            let px = draw(renderer, &camera, &batches);
            let x = wall_column(&camera);
            for (v, max_ratio) in [
                (0.25, CLASS_RATIO),
                (0.5, NORMAL_RATIO),
                (0.75, NORMAL_RATIO),
            ] {
                let y = row_at(&camera, v);
                let line = (y as usize - 4..=y as usize + 4)
                    .map(|row| luma(&px, x, row))
                    .fold(f64::MAX, f64::min);
                let band = luma(&px, x, (y + 8.0) as usize);
                let ratio = line / band;
                println!(
                    "{:?} #{r:02X}{g:02X}{b:02X} boundary {v}: line {line:.1}, band {band:.1}, ratio {ratio:.2}, step {:.1}",
                    theme.id,
                    band - line
                );
                // Written so a NaN ratio (a black band) fails too.
                if ratio.is_nan() || ratio > max_ratio || band - line < MIN_STEP {
                    failures.push(format!(
                        "{:?} #{r:02X}{g:02X}{b:02X} at {v}: ratio {ratio:.2} (max {max_ratio}), step {:.1} (min {MIN_STEP})",
                        theme.id,
                        band - line
                    ));
                }
            }
        }
    }
}

#[test]
fn lit_floor_is_brighter_and_a_table_write_clears_it() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let shares = [0.25, 0.25, 0.25, 0.25];
    let plain = strip_words(&shares, &[]);
    let lit = strip_words(&shares, &[0, LIT, 0, 0]);
    renderer.write_floors(OFFSET, &plain);
    let (camera, batches) = tower(&mut renderer, strip_ref(OFFSET, 4), 60.0);
    renderer.set_floors_factor(1.0);
    // Lighting a band changes that band alone: without Night's bloom
    // (#114), which glows onto the neighbours (checked at the end).
    let with_bloom = renderer.requested_quality();
    renderer.set_quality(RenderQuality {
        bloom: Bloom::Off,
        ..with_bloom
    });
    let before = draw(&mut renderer, &camera, &batches);

    renderer.write_floors(OFFSET, &lit);
    let lit_px = draw(&mut renderer, &camera, &batches);
    let x = wall_column(&camera);
    let mid = |v: f64| row_at(&camera, v) as usize;
    let (above, band, below) = (
        luma(&lit_px, x, mid(0.125)),
        luma(&lit_px, x, mid(0.375)),
        luma(&lit_px, x, mid(0.625)),
    );
    println!("lit band {band:.1}, neighbours {above:.1} and {below:.1}");
    assert!(band > above + 20.0 && band > below + 20.0);
    assert_eq!(luma(&lit_px, x, mid(0.125)), luma(&before, x, mid(0.125)));

    // Clearing the flag through a table write restores the image exactly.
    renderer.write_floors(OFFSET, &plain);
    let after = draw(&mut renderer, &camera, &batches);
    assert!(
        after == before,
        "clearing the lit flag should restore the image"
    );

    // Blueprint tints a lit band towards its accent: clearly different.
    renderer.set_theme(&Theme::blueprint());
    let ink_plain = draw(&mut renderer, &camera, &batches);
    renderer.write_floors(OFFSET, &lit);
    let ink_lit = draw(&mut renderer, &camera, &batches);
    let (p, l) = (
        luma(&ink_plain, x, mid(0.375)),
        luma(&ink_lit, x, mid(0.375)),
    );
    println!("blueprint band {p:.1}, lit {l:.1}");
    assert!((p - l).abs() > 15.0);
    assert_eq!(
        luma(&ink_plain, x, mid(0.625)),
        luma(&ink_lit, x, mid(0.625))
    );

    // Night's bloom (#114): the lit band glows onto its neighbours, and
    // still stands out from them as clearly as without bloom. Blueprint
    // draws no bloom: the same image with the setting on.
    let ink_bloom_setting = {
        renderer.set_quality(with_bloom);
        draw(&mut renderer, &camera, &batches)
    };
    assert!(ink_bloom_setting == ink_lit, "Blueprint draws no bloom");
    renderer.set_theme(&Theme::night());
    let bloom_px = draw(&mut renderer, &camera, &batches);
    let (above_b, band_b, below_b) = (
        luma(&bloom_px, x, mid(0.125)),
        luma(&bloom_px, x, mid(0.375)),
        luma(&bloom_px, x, mid(0.625)),
    );
    println!("with bloom: lit band {band_b:.1}, neighbours {above_b:.1} and {below_b:.1}");
    assert!(
        above_b > above && below_b > below,
        "bloom glows onto the neighbours"
    );
    assert!(band_b > above_b + 20.0 && band_b > below_b + 20.0);
}

#[test]
fn floors_off_draws_the_plain_image_exactly() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let words = strip_words(&[0.1, 0.2, 0.3, 0.4], &[CLASS_BREAK, LIT, 0, LIT]);
    renderer.write_floors(OFFSET, &words);
    for theme in [Theme::night(), Theme::blueprint()] {
        renderer.set_theme(&theme);
        check_off_is_plain(&mut renderer);
    }
}

fn check_off_is_plain(renderer: &mut Renderer) {
    // The plain image: no strip, as before #107.
    let (camera, plain_batches) = tower(renderer, 0, 60.0);
    renderer.set_floors_factor(1.0);
    let plain = draw(renderer, &camera, &plain_batches);

    let (camera, batches) = tower(renderer, strip_ref(OFFSET, 4), 60.0);
    renderer.set_floors_factor(0.0);
    let off = draw(renderer, &camera, &batches);
    assert!(off == plain, "floors off must not change a pixel");

    renderer.set_floors_factor(1.0);
    let on = draw(renderer, &camera, &batches);
    assert!(on != plain, "floors on should draw bands");
}

/// Mean and variance of luma over the inner part of the wall.
fn wall_stats(px: &[u8], camera: &MapCamera) -> (f64, f64, usize) {
    let half = FOOTPRINT as f64 * 0.76 / 2.0;
    let a = camera
        .project(DVec3::new(
            WALL_X - half * 0.6,
            WALL_Y,
            f64::from(HEIGHT) * 0.9,
        ))
        .unwrap();
    let b = camera
        .project(DVec3::new(
            WALL_X + half * 0.6,
            WALL_Y,
            f64::from(HEIGHT) * 0.1,
        ))
        .unwrap();
    let mut v = Vec::new();
    for y in a.y.ceil() as usize..b.y.floor() as usize {
        for x in a.x.ceil() as usize..b.x.floor() as usize {
            v.push(luma(px, x, y));
        }
    }
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let var = v.iter().map(|l| (l - mean).powi(2)).sum::<f64>() / n;
    (mean, var, v.len())
}

#[test]
fn many_thin_floors_fade_instead_of_shimmering() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    // 255 bands of uneven height, every fifth after a class line.
    let shares: Vec<f64> = (0..MAX_FLOORS).map(|i| 1.0 + (i % 3) as f64).collect();
    let total: f64 = shares.iter().sum();
    let shares: Vec<f64> = shares.iter().map(|s| s / total).collect();
    let flags: Vec<u32> = (0..MAX_FLOORS)
        .map(|i| if i % 5 == 0 { CLASS_BREAK } else { 0 })
        .collect();
    renderer.write_floors(OFFSET, &strip_words(&shares, &flags));

    // Far enough that the facade is under 255 pixels tall: every band is
    // under a pixel.
    let (camera, batches) = tower(&mut renderer, strip_ref(OFFSET, MAX_FLOORS), 100.0);
    let height_px = row_at(&camera, 1.0) - row_at(&camera, 0.0);
    println!("facade {height_px:.1} px tall for {MAX_FLOORS} bands");
    assert!(height_px < MAX_FLOORS as f64 && height_px > 20.0);

    renderer.set_floors_factor(0.0);
    let off = draw(&mut renderer, &camera, &batches);
    renderer.set_floors_factor(1.0);
    let on = draw(&mut renderer, &camera, &batches);
    let (m_off, v_off, n) = wall_stats(&off, &camera);
    let (m_on, v_on, _) = wall_stats(&on, &camera);
    println!(
        "{n} facade pixels: floors off mean {m_off:.2} var {v_off:.3}; on mean {m_on:.2} var {v_on:.3}"
    );
    assert!(n > 100);
    assert!(
        v_on <= v_off + 1.0,
        "bands under a pixel must not add noise"
    );
    assert!((m_on - m_off).abs() <= 1.0);
}

#[test]
fn floor_table_grows_across_rows_and_keeps_its_words() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    assert_eq!(renderer.floor_capacity(), 2048);
    let a: Vec<u32> = (1..=20).collect();
    renderer.write_floors(2040, &a);
    assert_eq!(renderer.floor_capacity(), 4096);
    let t = renderer.read_floors().expect("read back");
    assert_eq!(&t[2040..2060], &a[..]);
    assert!(t[..2040].iter().all(|&w| w == 0));

    // Past 2048 rows (the WebGL2 limit), where the adapter allows it.
    let rows = 2048u32;
    if renderer.max_texture_dimension() > rows {
        let at = rows * 2048 - 3;
        let b: Vec<u32> = (100..110).collect();
        renderer.write_floors(at, &b);
        assert!(renderer.floor_capacity() >= u64::from(rows + 1) * 2048);
        let t = renderer.read_floors().expect("read back");
        assert_eq!(&t[2040..2060], &a[..], "growth keeps the old words");
        assert_eq!(&t[at as usize..at as usize + 10], &b[..]);
        // A partial write in the middle leaves its neighbours alone.
        renderer.write_floors(2045, &[7, 8]);
        let t = renderer.read_floors().expect("read back");
        assert_eq!(&t[2044..2048], &[5, 7, 8, 8]);
    } else {
        println!(
            "adapter limit {} rows: 2048-row growth not checked",
            renderer.max_texture_dimension()
        );
    }
}

#[test]
fn map_renderer_routes_floor_words_and_sets_the_factor_by_level() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut map = MapRenderer::new(renderer);
    // No scene, no zoom level: floors off.
    assert_eq!(map.floors_factor(), 0.0);
    let words: std::sync::Arc<[u32]> = vec![11, 12, 13].into();
    map.apply(
        &DiffBatch {
            version: 1,
            diffs: vec![SceneDiff::Floors {
                offset: 5000,
                words,
            }],
        },
        0.0,
    )
    .expect("applies");
    let t = map.renderer().read_floors().expect("read back");
    assert_eq!(&t[5000..5003], &[11, 12, 13]);
}
