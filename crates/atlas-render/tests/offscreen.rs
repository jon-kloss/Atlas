//! Renders a known small scene offscreen and checks chosen pixels.
//!
//! Runs wherever a graphics adapter exists (a software one such as Mesa
//! lavapipe is enough). Without one it prints "skipped: no adapter" and
//! passes, unless `ATLAS_REQUIRE_ADAPTER=1` is set, in which case it fails so
//! CI can prove the test really ran.

use atlas_render::{
    AntiAliasing, BatchFade, BlockInstance, BlockRole, BuildingBatch, BuildingInstance, FrameSkip,
    MapCamera, NIGHT_GROUND_SRGB, PhysicalSize, RenderError, RenderQuality, RenderTarget, Renderer,
    RendererOptions, Shape, pack_rgba,
};
mod common;

use glam::{DVec2, DVec3};

const W: u32 = 96;
const H: u32 = 64;
/// The scene sits a million cells from the world origin to exercise the
/// camera-relative path on a real GPU.
const FAR: f64 = 1_000_000.0;

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(W, H),
        RendererOptions::default(),
    ) {
        Ok(r) => {
            let info = r.adapter_info();
            println!(
                "adapter: {} ({:?}, {:?})",
                info.name, info.backend, info.device_type
            );
            Some(r)
        }
        // No adapter, or an adapter that cannot open a device (some hosted
        // runners expose a paravirtual one): skip, unless CI requires it.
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

fn pixel(pixels: &[u8], p: DVec2) -> [u8; 3] {
    let x = p.x.floor() as usize;
    let y = p.y.floor() as usize;
    assert!(x < W as usize && y < H as usize, "pixel {p} off target");
    let i = (y * W as usize + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn is_ground(c: [u8; 3]) -> bool {
    c.iter()
        .zip(NIGHT_GROUND_SRGB)
        .all(|(&a, b)| a.abs_diff(b) <= 2)
}

/// Red dominates: building lit in its red instance colour.
fn is_red(c: [u8; 3]) -> bool {
    c[0] > 120 && c[1] < 60 && c[2] < 60
}

fn is_green(c: [u8; 3]) -> bool {
    c[1] > 120 && c[0] < 60 && c[2] < 60
}

fn is_blue(c: [u8; 3]) -> bool {
    c[2] > 120 && c[0] < 60 && c[1] < 60
}

struct Scene {
    camera: MapCamera,
    batches: Vec<BuildingBatch>,
    red_top: DVec3,
    blue_top: DVec3,
    ground: DVec3,
}

fn scene(renderer: &mut Renderer) -> Scene {
    let red = pack_rgba(230, 20, 20, 255);
    let green = pack_rgba(20, 230, 20, 255);
    let blue = pack_rgba(20, 20, 230, 255);
    // Two buildings in one buffer, drawn as two batches with different
    // origins, so the shared buffer and per-draw offsets are both exercised.
    let instances = [
        BuildingInstance {
            local_xy: [0.0, 0.0],
            footprint: 4.0,
            height_a: 3.0,
            height_b: 3.0,
            color_a: red,
            color_b: green,
            flags: 0,
            strip: 0,
            id: 0,
        },
        BuildingInstance {
            local_xy: [0.0, 0.0],
            footprint: 4.0,
            height_a: 2.0,
            height_b: 2.0,
            color_a: blue,
            color_b: blue,
            flags: 0,
            strip: 0,
            id: 0,
        },
    ];
    let buffer = renderer.upload_instances(&instances);
    let red_origin = DVec3::new(FAR - 8.0, FAR, 0.0);
    let blue_origin = DVec3::new(FAR + 4.0, FAR, 0.0);
    let batches = vec![
        BuildingBatch {
            buffer,
            origin: red_origin,
            instances: 0..1,
            shape: Shape::Tower,
            fade: BatchFade::Solid,
        },
        BuildingBatch {
            buffer,
            origin: blue_origin,
            instances: 1..2,
            shape: Shape::Tower,
            fade: BatchFade::Solid,
        },
    ];
    let mut camera = MapCamera {
        target: DVec2::new(FAR, FAR + 2.0),
        distance: 40.0,
        heading: 0.0,
        tilt: 0.0,
        ..MapCamera::default()
    };
    camera.set_viewport(W, H);
    Scene {
        camera,
        batches,
        red_top: red_origin + DVec3::new(2.0, 2.0, 3.0),
        blue_top: blue_origin + DVec3::new(2.0, 2.0, 2.0),
        ground: DVec3::new(FAR, FAR + 12.0, 0.0),
    }
}

#[test]
fn offscreen_scene_has_buildings_and_ground_where_expected() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let s = scene(&mut renderer);
    // Both paths (#113): HDR with MSAA, and the M0 path.
    for quality in [RenderQuality::HIGH, RenderQuality::LOW] {
        assert_eq!(renderer.set_quality(quality), quality, "lavapipe has both");
        check_scene(&mut renderer, &s);
    }
}

fn check_scene(renderer: &mut Renderer, s: &Scene) {
    let stats = renderer.render(&s.camera, &s.batches);
    assert_eq!(stats.skipped, None);
    assert_eq!(stats.instances, 2, "true instance count");
    // Plus the tone map with HDR (#113): exactly one draw.
    assert_eq!(stats.post_draw_calls, renderer.post_draw_calls());
    assert_eq!(
        stats.draw_calls,
        3 + stats.post_draw_calls,
        "ground plus two batches"
    );
    assert!(stats.cpu_encode_ms >= 0.0);

    let pixels = renderer.read_pixels().expect("read back");
    assert_eq!(pixels.len(), (W * H * 4) as usize);

    let red_px = s.camera.project(s.red_top).unwrap();
    let blue_px = s.camera.project(s.blue_top).unwrap();
    let ground_px = s.camera.project(s.ground).unwrap();
    let (r, b, g) = (
        pixel(&pixels, red_px),
        pixel(&pixels, blue_px),
        pixel(&pixels, ground_px),
    );
    println!(
        "red building {red_px}: {r:?}, blue building {blue_px}: {b:?}, ground {ground_px}: {g:?}"
    );
    assert!(is_red(r), "expected red building at {red_px}, got {r:?}");
    assert!(is_blue(b), "expected blue building at {blue_px}, got {b:?}");
    assert!(
        is_ground(g),
        "expected ground #070B18 at {ground_px}, got {g:?}"
    );

    // Street between plot edge and building (the 12% inset) shows ground.
    let street = s
        .camera
        .project(s.red_top - DVec3::new(1.95, 1.95, 3.0))
        .unwrap();
    let st = pixel(&pixels, street);
    if renderer.quality().aa == AntiAliasing::Off {
        assert!(is_ground(st), "expected street at {street}, got {st:?}");
    } else {
        // The street is about a pixel wide here: with MSAA its pixel mixes
        // ground and wall, but it is no longer the lit roof.
        assert!(st[0] < r[0], "expected street at {street}, got {st:?}");
    }
}

#[test]
fn lens_blend_switches_colour_set_on_gpu() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let s = scene(&mut renderer);
    renderer.set_lens_blend(1.0);
    renderer.render(&s.camera, &s.batches);
    let pixels = renderer.read_pixels().expect("read back");
    let c = pixel(&pixels, s.camera.project(s.red_top).unwrap());
    assert!(is_green(c), "set b should be green, got {c:?}");
}

#[test]
fn stats_count_only_valid_batches() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let s = scene(&mut renderer);
    let mut batches = s.batches.clone();
    let buffer = batches[0].buffer;
    // Empty range, past-the-end range, and a removed buffer are all skipped.
    batches.push(BuildingBatch {
        buffer,
        origin: DVec3::ZERO,
        instances: 1..1,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    });
    batches.push(BuildingBatch {
        buffer,
        origin: DVec3::ZERO,
        instances: 0..3,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    });
    let gone = renderer.upload_instances(&[BuildingInstance::default()]);
    renderer.remove_instances(gone);
    // A new upload reuses the freed slot; the stale id must still be invalid.
    let _reuse = renderer.upload_instances(&[BuildingInstance::default(); 4]);
    assert!(!renderer.write_instances(gone, 0, &[BuildingInstance::default()]));
    batches.push(BuildingBatch {
        buffer: gone,
        origin: DVec3::ZERO,
        instances: 0..1,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    });
    let stats = renderer.render(&s.camera, &batches);
    assert_eq!(
        (stats.instances, stats.draw_calls),
        (2, 3 + renderer.post_draw_calls())
    );

    // More batches than the initial per-draw slots: the buffer grows and
    // every draw is counted.
    let many: Vec<BuildingBatch> = (0..300)
        .map(|i| BuildingBatch {
            buffer,
            origin: DVec3::new(FAR + f64::from(i) * 5.0, FAR, 0.0),
            instances: 0..2,
            shape: Shape::Tower,
            fade: BatchFade::Solid,
        })
        .collect();
    let stats = renderer.render(&s.camera, &many);
    assert_eq!(
        (stats.instances, stats.draw_calls),
        (600, 301 + renderer.post_draw_calls())
    );
}

#[test]
fn zero_size_skips_and_resize_recovers() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let s = scene(&mut renderer);
    renderer.resize(PhysicalSize::new(0, 0));
    let stats = renderer.render(&s.camera, &s.batches);
    assert_eq!(stats.skipped, Some(FrameSkip::ZeroSize));
    assert_eq!((stats.instances, stats.draw_calls), (0, 0));

    renderer.resize(PhysicalSize::new(W, H));
    let stats = renderer.render(&s.camera, &s.batches);
    assert_eq!(stats.skipped, None);
    let pixels = renderer.read_pixels().expect("read back");
    let c = pixel(&pixels, s.camera.project(s.red_top).unwrap());
    assert!(is_red(c), "after resize, got {c:?}");
}

#[test]
fn blocks_and_plates_draw_and_count_apart() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let green = pack_rgba(20, 230, 20, 255);
    let blue = pack_rgba(20, 20, 230, 255);
    let origin = DVec3::new(FAR, FAR, 0.0);
    let plate = renderer.upload_blocks(
        &[BlockInstance {
            local_xy: [-14.0, -8.0],
            size: [28.0, 20.0],
            height_a: 0.05,
            height_b: 0.05,
            color_a: blue,
            color_b: blue,
            id: 0,
        }],
        BlockRole::Plate,
    );
    let block = renderer.upload_blocks(
        &[BlockInstance {
            local_xy: [-6.0, 0.0],
            size: [12.0, 4.0],
            height_a: 2.0,
            height_b: 2.0,
            color_a: green,
            color_b: green,
            id: 0,
        }],
        BlockRole::Merged,
    );
    // Blocks cannot take building writes.
    assert!(!renderer.write_instances(block, 0, &[BuildingInstance::default()]));
    let batches = [
        BuildingBatch {
            buffer: plate,
            origin,
            instances: 0..1,
            shape: Shape::Tower,
            fade: BatchFade::Solid,
        },
        BuildingBatch {
            buffer: block,
            origin,
            instances: 0..1,
            shape: Shape::Tower,
            fade: BatchFade::Solid,
        },
    ];
    let mut camera = MapCamera {
        target: DVec2::new(FAR, FAR + 2.0),
        distance: 40.0,
        tilt: 0.0,
        ..MapCamera::default()
    };
    camera.set_viewport(W, H);
    let stats = renderer.render(&camera, &batches);
    assert_eq!(stats.instances, 1, "merged block counts, plate does not");
    assert_eq!(stats.plate_instances, 1);
    assert_eq!(
        stats.draw_calls,
        3 + renderer.post_draw_calls(),
        "ground, plate, block"
    );
    let pixels = renderer.read_pixels().expect("read back");
    // Near the block's corner, inside it: no inset for blocks.
    let corner = camera.project(origin + DVec3::new(-5.7, 0.3, 2.0)).unwrap();
    let c = pixel(&pixels, corner);
    assert!(is_green(c), "block corner at {corner}: {c:?}");
    // On the plate, away from the block.
    let on_plate = camera
        .project(origin + DVec3::new(0.0, -5.0, 0.05))
        .unwrap();
    let p = pixel(&pixels, on_plate);
    // Night draws a plate in its colour at low saturation (#108): blue
    // leads, not at full strength.
    assert!(
        p[2] > p[0] + 30 && p[2] > p[1] + 30 && !is_ground(p),
        "plate at {on_plate}: {p:?}"
    );
    // Off the plate: ground.
    let off = camera.project(origin + DVec3::new(0.0, 15.0, 0.0)).unwrap();
    assert!(is_ground(pixel(&pixels, off)));
}

#[test]
fn oversize_target_is_an_error_and_resize_does_not_panic() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    let max = r.max_texture_dimension();
    let big = PhysicalSize::new(max + 1, max + 1);
    match Renderer::new_blocking(RenderTarget::Offscreen, big, RendererOptions::default()) {
        Err(RenderError::TargetTooLarge { max: m, .. }) => assert_eq!(m, max),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("oversize creation succeeded"),
    }
    r.resize(big);
    let cam = MapCamera::default();
    assert_eq!(r.render(&cam, &[]).skipped, Some(FrameSkip::Oversize));
    assert!(matches!(
        r.read_pixels(),
        Err(RenderError::TargetTooLarge { .. })
    ));
    r.resize(PhysicalSize::new(W, H));
    assert_eq!(r.render(&cam, &[]).skipped, None);
    assert_eq!(r.read_pixels().expect("read").len(), (W * H * 4) as usize);
}

#[test]
fn finish_frame_waits_and_reports_gpu_time_when_supported() {
    let _gpu = common::gpu_lock();
    let Ok(mut renderer) = Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(W, H),
        RendererOptions {
            gpu_timing: true,
            ..RendererOptions::default()
        },
    ) else {
        // renderer_or_skip covers the no-adapter case and the CI requirement.
        assert!(renderer_or_skip().is_none());
        return;
    };
    // Nothing drawn yet: nothing to time.
    assert_eq!(renderer.finish_frame().expect("wait"), None);
    let mut camera = MapCamera::default();
    camera.set_viewport(W, H);
    let stats = renderer.render(&camera, &[]);
    assert!(stats.skipped.is_none());
    let gpu = renderer.finish_frame().expect("wait");
    if renderer.gpu_timing_supported() {
        let ms = gpu.expect("timed pass");
        assert!(ms.is_finite() && ms >= 0.0, "{ms}");
    } else {
        assert_eq!(gpu, None);
    }
    // The read-back is consumed: a second call has nothing new.
    assert_eq!(renderer.finish_frame().expect("wait"), None);
    // Without timing asked for, nothing is timed.
    let mut plain = renderer_or_skip().unwrap();
    assert!(!plain.gpu_timing_supported());
    plain.render(&camera, &[]);
    assert_eq!(plain.finish_frame().expect("wait"), None);
}

#[test]
fn render_solid_fills_the_target_with_one_colour() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    for colour in [[0x20, 0xC0, 0x60], [0xFF, 0x00, 0xFF], [0x07, 0x0B, 0x18]] {
        let stats = r.render_solid(colour);
        assert_eq!(stats.skipped, None);
        assert_eq!((stats.instances, stats.draw_calls), (0, 0));
        let pixels = r.read_pixels().expect("read back");
        for p in [
            DVec2::new(0.0, 0.0),
            DVec2::new(f64::from(W) - 1.0, f64::from(H) - 1.0),
            DVec2::new(f64::from(W) * 0.5, f64::from(H) * 0.5),
        ] {
            let c = pixel(&pixels, p);
            assert!(
                c.iter().zip(colour).all(|(&a, b)| a.abs_diff(b) <= 1),
                "{c:?} at {p}, expected {colour:?}"
            );
        }
    }
    // The normal scene still draws afterwards.
    let stats = r.render(&MapCamera::default(), &[]);
    assert_eq!(stats.skipped, None);
    assert_eq!(stats.draw_calls, 1 + r.post_draw_calls());
}

/// An offscreen renderer has no window surface, so nothing can acquire or
/// present it from another thread (#50), and it can still reconfigure and
/// render as before.
#[test]
fn offscreen_has_no_surface_link() {
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    assert!(r.surface_link().is_none());
    r.reconfigure();
    let camera = atlas_render::MapCamera::default();
    let stats = r.render(&camera, &[]);
    assert!(stats.skipped.is_none());
    assert!(stats.acquire_ms >= 0.0 && stats.present_ms >= 0.0);
}
