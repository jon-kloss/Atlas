//! The HDR scene target, the tone map and MSAA (#113), offscreen on
//! whatever adapter exists (Mesa lavapipe in CI). Without an adapter each
//! test prints "skipped" and passes, unless `ATLAS_REQUIRE_ADAPTER=1`.

use atlas_render::{
    AntiAliasing, BatchFade, Bloom, BuildingBatch, BuildingInstance, MapCamera, PhysicalSize,
    RenderError, RenderQuality, RenderTarget, Renderer, RendererOptions, Shape, Theme, ToneMap,
    pack_rgba, tone_map,
};
use glam::{DVec2, DVec3};
mod common;

const W: u32 = 96;
const H: u32 = 64;
const FAR: f64 = 1_000_000.0;
const TARGETS: [RenderTarget; 2] = [RenderTarget::Offscreen, RenderTarget::OffscreenNoSrgbView];

/// Every combination of HDR and MSAA, high first. Without bloom (#114),
/// which has its own tests (`bloom.rs`), so edges are only what the tone
/// map and the resolve make them.
const QUALITIES: [RenderQuality; 4] = [
    RenderQuality {
        bloom: Bloom::Off,
        ..RenderQuality::HIGH
    },
    RenderQuality {
        aa: AntiAliasing::Off,
        hdr: true,
        bloom: Bloom::Off,
    },
    RenderQuality {
        aa: AntiAliasing::Msaa4,
        hdr: false,
        bloom: Bloom::Off,
    },
    RenderQuality::LOW,
];

fn renderer_or_skip(target: RenderTarget, quality: RenderQuality) -> Option<Renderer> {
    let options = RendererOptions {
        quality,
        ..RendererOptions::default()
    };
    match Renderer::new_blocking(target, PhysicalSize::new(W, H), options) {
        Ok(r) => Some(r),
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

/// Like [`renderer_or_skip`], but also skips (with a note) when the adapter
/// cannot draw `quality`, so the tests stay honest on a weaker adapter.
fn renderer_at(target: RenderTarget, quality: RenderQuality) -> Option<Renderer> {
    let r = renderer_or_skip(target, quality)?;
    if r.quality() != quality {
        println!("skipped: adapter draws {:?}, not {quality:?}", r.quality());
        return None;
    }
    Some(r)
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn px(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * W as usize + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= tol)
}

fn world(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(FAR + x, FAR + y, z)
}

/// Straight down, turned 30 degrees so building edges cross the pixel grid
/// on the diagonal, fitted to a `side`-cell square with `margin` around it.
fn diagonal_camera(side: f64, margin: f64) -> MapCamera {
    let mut c = MapCamera {
        tilt: 0.0,
        heading: 30f64.to_radians(),
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c.fit(
        DVec2::splat(FAR - margin),
        DVec2::splat(FAR + side + margin),
    );
    c
}

/// One low, flat tower on a `side`-cell plot in `colour`.
fn tower(r: &mut Renderer, side: f32, colour: [u8; 3]) -> BuildingBatch {
    let c = pack_rgba(colour[0], colour[1], colour[2], 255);
    let buffer = r.upload_instances(&[BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: side,
        height_a: 0.05,
        height_b: 0.05,
        color_a: c,
        color_b: c,
        flags: 0,
        strip: 0,
        id: 0,
    }]);
    BuildingBatch {
        buffer,
        origin: world(0.0, 0.0, 0.0),
        instances: 0..1,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    }
}

#[test]
fn caps_are_probed_and_the_quality_follows_them() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(RenderTarget::Offscreen, RenderQuality::HIGH) else {
        return;
    };
    let caps = r.caps();
    println!("adapter {:?}: {caps:?}", r.adapter_info().name);
    assert_eq!(r.quality(), RenderQuality::HIGH.clamp(caps));
    // A software Vulkan adapter (CI) renders and resolves Rgba16Float.
    if r.adapter_info().backend == wgpu::Backend::Vulkan {
        assert!(caps.hdr && caps.msaa4 && caps.msaa4_ldr, "{caps:?}");
    }
    for q in [RenderQuality::HIGH].into_iter().chain(QUALITIES) {
        assert_eq!(r.set_quality(q), q.clamp(caps));
        assert_eq!(r.quality(), q.clamp(caps));
        // The tone map, plus the bloom passes at Night (#114).
        let post = u32::from(r.quality().hdr) + r.quality().bloom.draw_calls();
        assert_eq!(r.post_draw_calls(), post);
        let stats = r.render(&MapCamera::default(), &[]);
        assert_eq!(stats.skipped, None);
        assert_eq!(stats.post_draw_calls, post);
        // Ground plus the tone map: the story adds exactly one draw.
        assert_eq!(stats.draw_calls, 1 + stats.post_draw_calls);
    }
}

#[test]
fn theme_grounds_read_back_after_tone_mapping() {
    let _gpu = common::gpu_lock();
    for target in TARGETS {
        let Some(mut r) = renderer_at(target.clone(), RenderQuality::HIGH) else {
            continue;
        };
        for ((theme, tol), flat) in [(Theme::night(), 3), (Theme::blueprint(), 2)]
            .into_iter()
            .flat_map(|t| [(t, 0.0), (t, 1.0)])
        {
            r.set_theme(&theme);
            r.set_flat(flat);
            let stats = r.render(&MapCamera::default(), &[]);
            assert_eq!(stats.skipped, None);
            // The tone map, and bloom at Night only (#114).
            let bloom = if theme.id == Theme::night().id { 9 } else { 0 };
            assert_eq!(stats.bloom_draw_calls, bloom);
            assert_eq!(stats.post_draw_calls, 1 + bloom);
            let pixels = r.read_pixels().unwrap();
            for y in 0..H as usize {
                for x in 0..W as usize {
                    let c = px(&pixels, x, y);
                    assert!(
                        near(c, theme.ground, tol),
                        "{target:?} {:?}: {c:?} at ({x}, {y}), want {:?}",
                        theme.id,
                        theme.ground
                    );
                }
            }
        }
    }
}

/// Pixels next to the ground whose colour is a fifth to a half of the way
/// from the ground to the brightest pixel: only partial coverage makes them.
/// Without MSAA a pixel beside the ground is either ground or the roof's
/// glowing edge, which is the full lens colour.
fn partly_covered(pixels: &[u8], ground: [u8; 3]) -> usize {
    let sum = |c: [u8; 3]| c.iter().map(|&v| f32::from(v)).sum::<f32>();
    let g = sum(ground);
    let mut top = g;
    for y in 0..H as usize {
        for x in 0..W as usize {
            top = top.max(sum(px(pixels, x, y)));
        }
    }
    assert!(top > g + 100.0, "no building drawn");
    let mut count = 0;
    for y in 1..H as usize - 1 {
        for x in 1..W as usize - 1 {
            let c = px(pixels, x, y);
            if near(c, ground, 2) {
                continue;
            }
            let by_ground = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .iter()
                .any(|&(nx, ny)| near(px(pixels, nx, ny), ground, 2));
            let t = (sum(c) - g) / (top - g);
            if by_ground && (0.2..0.5).contains(&t) {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn msaa_smooths_diagonal_edges_and_off_leaves_none() {
    let _gpu = common::gpu_lock();
    let ground = Theme::night().ground;
    for quality in QUALITIES {
        let Some(mut r) = renderer_at(RenderTarget::Offscreen, quality) else {
            continue;
        };
        let batch = tower(&mut r, 10.0, [200, 120, 40]);
        // 3D, then the 2D map (#115), which draws through the same targets.
        for flat in [0.0, 1.0] {
            r.set_flat(flat);
            let stats = r.render(&diagonal_camera(10.0, 4.0), std::slice::from_ref(&batch));
            assert_eq!(stats.skipped, None);
            let pixels = r.read_pixels().unwrap();
            let n = partly_covered(&pixels, ground);
            println!("{quality:?} flat {flat}: {n} partly covered edge pixels");
            match quality.aa {
                AntiAliasing::Off => assert_eq!(n, 0, "{quality:?} flat {flat}"),
                // The square's outline is about 150 pixels long.
                AntiAliasing::Msaa4 => assert!(n >= 10, "{quality:?} flat {flat}: only {n}"),
            }
        }
    }
}

/// The HDR path draws what the M0 path draws: buildings in every SDD 4.4
/// token colour of the theme read as themselves (within 3 per channel) in
/// Night and Blueprint, on both kinds of output.
#[test]
fn hdr_off_renders_the_same_scene() {
    let _gpu = common::gpu_lock();
    let hdr_no_aa = QUALITIES[1];
    for target in TARGETS {
        let (Some(mut low), Some(mut hdr)) = (
            renderer_at(target.clone(), RenderQuality::LOW),
            renderer_at(target.clone(), hdr_no_aa),
        ) else {
            continue;
        };
        for theme in [Theme::night(), Theme::blueprint()] {
            let mut worst = 0;
            for (name, colour) in theme.tokens() {
                let mut shots = Vec::new();
                for r in [&mut low, &mut hdr] {
                    r.set_theme(&theme);
                    let batch = tower(r, 10.0, colour);
                    let stats = r.render(&diagonal_camera(10.0, 4.0), std::slice::from_ref(&batch));
                    assert_eq!(stats.skipped, None);
                    shots.push(r.read_pixels().unwrap());
                    r.remove_instances(batch.buffer);
                }
                let d = shots[0]
                    .iter()
                    .zip(&shots[1])
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(d <= 3, "{target:?} {:?} {name}: {d}", theme.id);
                worst = worst.max(d);
            }
            println!("{target:?} {:?}: largest difference {worst}", theme.id);
        }
    }
}

/// A Night roof edge brighter than the knee comes out where the CPU curve
/// puts it, and is not clipped by the M0 path's straight copy.
#[test]
fn bright_colours_roll_off_as_the_cpu_curve_says() {
    let _gpu = common::gpu_lock();
    let colour = [255, 30, 30];
    let mut reds = Vec::new();
    for quality in [RenderQuality::LOW, QUALITIES[1]] {
        let Some(mut r) = renderer_at(RenderTarget::OffscreenNoSrgbView, quality) else {
            return;
        };
        let batch = tower(&mut r, 10.0, colour);
        r.render(&diagonal_camera(10.0, 4.0), &[batch]);
        let pixels = r.read_pixels().unwrap();
        // The glowing roof edge is the full lens colour: the reddest pixel.
        let red = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c[0])
            .max()
            .unwrap();
        reds.push(red);
    }
    let want = linear_to_srgb(tone_map(ToneMap::Filmic, srgb_to_linear(colour[0])));
    println!("edge red: M0 {}, HDR {} (curve {want})", reds[0], reds[1]);
    assert!(reds[0].abs_diff(colour[0]) <= 2, "M0 {}", reds[0]);
    assert!(reds[1].abs_diff(want) <= 2, "HDR {} want {want}", reds[1]);
    assert!(reds[1] < reds[0]);
}

#[test]
fn resize_recreates_every_scene_target() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_at(RenderTarget::Offscreen, RenderQuality::HIGH) else {
        return;
    };
    let ground = Theme::night().ground;
    for (w, h) in [(W / 2, H + 9), (0, 0), (W, H), (33, 17)] {
        r.resize(PhysicalSize::new(w, h));
        let stats = r.render(&MapCamera::default(), &[]);
        if w == 0 {
            assert_eq!(stats.skipped, Some(atlas_render::FrameSkip::ZeroSize));
            continue;
        }
        assert_eq!(stats.skipped, None, "{w}x{h}");
        let pixels = r.read_pixels().unwrap();
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        for c in pixels.as_chunks::<4>().0 {
            assert!(near([c[0], c[1], c[2]], ground, 3), "{w}x{h}: {c:?}");
        }
        // A quality change at this size keeps working too.
        let q = r.set_quality(RenderQuality::LOW);
        assert_eq!(r.render(&MapCamera::default(), &[]).skipped, None);
        r.set_quality(RenderQuality::HIGH);
        assert_eq!(q, RenderQuality::LOW);
    }
}

/// A building fading in at 0.5 (#112) keeps its 4x4 dither on every path:
/// the discard is per pixel and MSAA keeps or drops all four samples of a
/// pixel together, so the resolve never blends neighbouring pixels and the
/// pattern shows about half the roof, as without MSAA.
#[test]
fn dithered_fade_keeps_its_pattern_with_msaa_and_hdr() {
    let _gpu = common::gpu_lock();
    let ground = Theme::night().ground;
    let mut shares = Vec::new();
    for quality in QUALITIES {
        let Some(mut r) = renderer_at(RenderTarget::Offscreen, quality) else {
            continue;
        };
        let camera = diagonal_camera(10.0, 4.0);
        let mut batch = tower(&mut r, 10.0, [200, 120, 40]);
        batch.fade = BatchFade::In(0.5);
        let stats = r.render(&camera, std::slice::from_ref(&batch));
        assert_eq!(stats.skipped, None);
        let pixels = r.read_pixels().unwrap();
        // The middle of the roof, well inside its edges.
        let centre = camera.project(world(5.0, 5.0, 0.05)).unwrap();
        let (cx, cy) = (centre.x as usize, centre.y as usize);
        let (mut shown, mut total) = (0, 0);
        for y in cy - 6..cy + 6 {
            for x in cx - 6..cx + 6 {
                total += 1;
                if !near(px(&pixels, x, y), ground, 2) {
                    shown += 1;
                }
            }
        }
        let share = f64::from(shown) / f64::from(total);
        println!("{quality:?}: {shown} of {total} roof pixels drawn at fade 0.5");
        assert!((0.4..=0.6).contains(&share), "{quality:?}: {share}");
        shares.push(shown);
    }
    // The same count on every path.
    assert!(shares.windows(2).all(|w| w[0] == w[1]), "{shares:?}");
}
