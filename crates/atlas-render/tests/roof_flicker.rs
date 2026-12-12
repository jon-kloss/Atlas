//! Roofs must not flicker as the camera moves (#272).
//!
//! Like `shapes.rs`, it skips without an adapter unless
//! `ATLAS_REQUIRE_ADAPTER=1` is set.

use atlas_render::{
    BatchFade, BuildingBatch, BuildingInstance, MapCamera, PhysicalSize, RenderError, RenderTarget,
    Renderer, RendererOptions, Shape, pack_rgba,
};
mod common;

use glam::{DVec2, DVec3};

const W: u32 = 320;
const H: u32 = 240;
const FAR: f64 = 1_000_000.0;
const PLOT: f32 = 10.0;
const N: u32 = 12;
const HEIGHT: f32 = 4.0;

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(W, H),
        RendererOptions::default(),
    ) {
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

fn camera() -> MapCamera {
    let mut c = MapCamera {
        tilt: 70f64.to_radians(),
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    let side = f64::from(PLOT) * f64::from(N);
    c.target = DVec2::new(FAR + side / 2.0, FAR + side * 0.45);
    c.distance = side * 0.9;
    c
}

fn shoot(r: &mut Renderer, camera: &MapCamera) -> Vec<u8> {
    let colour = pack_rgba(230, 200, 60, 255);
    let instances: Vec<BuildingInstance> = (0..N * N)
        .map(|i| BuildingInstance {
            local_xy: [(i % N) as f32 * PLOT, (i / N) as f32 * PLOT],
            footprint: PLOT,
            height_a: HEIGHT,
            height_b: HEIGHT,
            color_a: colour,
            color_b: colour,
            flags: BuildingInstance::flags_for(Shape::TestTower, 0),
            strip: 0,
            id: i + 1,
        })
        .collect();
    let buffer = r.upload_instances(&instances);
    let batch = BuildingBatch {
        buffer,
        origin: DVec3::new(FAR, FAR, 0.0),
        instances: 0..N * N,
        shape: Shape::TestTower,
        fade: BatchFade::Solid,
    };
    let stats = r.render(camera, &[batch]);
    assert_eq!(stats.skipped, None);
    let pixels = r.read_pixels().expect("read back");
    r.remove_instances(buffer);
    pixels
}

/// Whether pixel centre `p` lies well inside some roof in `camera`'s view.
fn inside_roof(camera: &MapCamera, p: DVec2) -> bool {
    let z = f64::from(HEIGHT);
    let (origin, dir) = camera.screen_ray_from(p);
    if dir.z.abs() < 1e-12 {
        return false;
    }
    let t = (z - origin.z) / dir.z;
    if t <= 0.0 {
        return false;
    }
    let hit = origin + dir * t;
    let plot = f64::from(PLOT);
    let (lx, ly) = (hit.x - FAR, hit.y - FAR);
    let n = f64::from(N);
    if lx < 0.0 || ly < 0.0 || lx >= plot * n || ly >= plot * n {
        return false;
    }
    let (fx, fy) = ((lx / plot).fract(), (ly / plot).fract());
    let m = 0.25;
    fx > m && fx < 1.0 - m && fy > m && fy < 1.0 - m
}

fn luma(px: &[u8], x: u32, y: u32) -> i32 {
    let i = ((y * W + x) * 4) as usize;
    i32::from(px[i]) + i32::from(px[i + 1]) + i32::from(px[i + 2])
}

/// Mean luma change of the pixels well inside a roof in both shots.
fn mean_roof_change(a: &MapCamera, b: &MapCamera, pa: &[u8], pb: &[u8]) -> (u32, f64) {
    let mut roof = 0u32;
    let mut sum = 0i64;
    for y in 0..H {
        for x in 0..W {
            let p = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            if inside_roof(a, p) && inside_roof(b, p) {
                roof += 1;
                sum += i64::from((luma(pa, x, y) - luma(pb, x, y)).abs());
            }
        }
    }
    (roof, sum as f64 / f64::from(roof.max(1)))
}

/// A field of hatched test roofs seen from far enough that their stripes
/// are about a pixel wide, drawn twice with the camera panned by 0.37 of a
/// pixel. The roofs must keep their colour: stripes too narrow to draw
/// fade to their mean (#272). Before the fix the mean change at the first
/// distance was 19.7 (sum of three 8-bit channels) on Mesa lavapipe; after
/// it, under 0.5. Close up the stripes must still be drawn.
#[test]
fn hatched_roofs_hold_still_under_a_sub_pixel_pan() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip() else {
        return;
    };
    // Close: stripes several pixels wide, still dark and light.
    let mut near = camera();
    near.distance *= 0.55;
    let shot = shoot(&mut r, &near);
    let (mut lo, mut hi) = (i32::MAX, 0);
    for y in 0..H {
        for x in 0..W {
            let p = DVec2::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            if inside_roof(&near, p) {
                let l = luma(&shot, x, y);
                lo = lo.min(l);
                hi = hi.max(l);
            }
        }
    }
    println!("close: roof luma {lo} to {hi}");
    assert!(
        hi - lo > 190,
        "close hatched roofs should alternate: luma {lo} to {hi}"
    );
    for scale in [1.0, 1.7, 2.8] {
        let mut a = camera();
        a.distance *= scale;
        let mut b = a;
        b.target.x += a.cells_per_pixel() * 0.37;
        let (pa, pb) = (shoot(&mut r, &a), shoot(&mut r, &b));
        let (roof, change) = mean_roof_change(&a, &b, &pa, &pb);
        println!("distance x{scale}: {roof} roof pixels, mean change {change:.2}");
        assert!(roof > 500, "too few roof pixels at x{scale}: {roof}");
        assert!(
            change < 2.0,
            "hatched roofs flicker at distance x{scale}: mean change {change:.2} per pixel"
        );
    }
}
