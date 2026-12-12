//! The 1,000,000-building city through `MapRenderer` (selection and the
//! real renderer): the renderer's own frame counts stay within 4,000
//! instances and 200 draw calls over a camera sweep (SDD 19, decision 0004).
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. A software
//! adapter is enough; no timing is taken.

mod common;

use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    MapCamera, MapRenderer, NIGHT_GROUND_SRGB, PhysicalSize, Projection, RenderError, RenderTarget,
    Renderer, RendererOptions,
};
use atlas_scene::Caps;
use glam::DVec2;

/// Small target, same aspect as the 2560 x 1440 camera viewport used for
/// selection.
const W: u32 = 256;
const H: u32 = 144;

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

/// A fly from the whole city to street level and back, turning and
/// tilting, then some fixed hard cases.
fn sweep(extent: (u32, u32)) -> Vec<MapCamera> {
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    let mut out = Vec::new();
    let steps = 120;
    for i in 0..=2 * steps {
        // 0..steps zooms in, steps..2*steps zooms out.
        let k = if i <= steps { i } else { 2 * steps - i };
        let t = f64::from(k) / f64::from(steps);
        let mut c = MapCamera {
            target: centre + DVec2::new(w * 0.2 * t, -h * 0.1 * t),
            distance: 9_000.0 * (5.0f64 / 9_000.0).powf(t),
            heading: f64::from(i) * 0.05,
            tilt: (0.2 + 0.9 * t).min(70f64.to_radians()),
            ..MapCamera::default()
        };
        c.set_viewport(2560, 1440);
        out.push(c);
    }
    for (target, distance, tilt) in [
        (DVec2::new(0.0, 0.0), 30.0, 1.2),
        (DVec2::new(w, -h), 300.0, 1.22),
        (centre, 2.0, 1.22),
        (centre, 1.0e7, 0.0),
        (DVec2::new(-1.0e5, 1.0e5), 100.0, 0.5),
    ] {
        let mut c = MapCamera {
            target,
            distance,
            tilt,
            ..MapCamera::default()
        };
        c.set_viewport(2560, 1440);
        out.push(c);
    }
    out
}

#[test]
fn renderer_frames_stay_within_caps_over_a_sweep() {
    sweep_within_caps(Projection::Perspective);
}

/// The same sweep on the 2D map (#115): orthographic, straight down.
#[test]
fn renderer_frames_stay_within_caps_over_a_2d_sweep() {
    sweep_within_caps(Projection::TopDown);
}

fn sweep_within_caps(projection: Projection) {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(1_000_000, atlas_layout::SyntheticParams::default().seed);
    let mut map = MapRenderer::new(renderer);
    if projection == Projection::TopDown {
        map.animations_mut().set_flat(1.0);
    }
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let caps = Caps::default();
    let (mut max_i, mut max_d, mut max_p) = (0, 0, 0);
    let cameras: Vec<MapCamera> = sweep(built.extent)
        .into_iter()
        .map(|c| MapCamera { projection, ..c })
        .collect();
    for (i, cam) in cameras.iter().enumerate() {
        let frame = map.frame(cam, 0.0);
        let (stats, sel) = (frame.render, frame.selection);
        assert_eq!(stats.skipped, None);
        assert_eq!(frame.mismatched, 0, "pose {i}");
        assert!(stats.instances <= caps.instances, "pose {i}: {stats:?}");
        assert!(stats.draw_calls <= caps.draw_calls, "pose {i}: {stats:?}");
        // The renderer counts exactly what selection planned, plus the
        // tone map (#113), which selection left room for.
        assert_eq!(stats.instances, sel.instances, "pose {i}");
        assert_eq!(
            stats.draw_calls,
            sel.draw_calls + stats.post_draw_calls,
            "pose {i}"
        );
        assert!(sel.draw_calls + map.renderer().reserved_draw_calls() <= caps.draw_calls);
        assert_eq!(stats.plate_instances, sel.plate_instances, "pose {i}");
        max_i = max_i.max(stats.instances);
        max_d = max_d.max(stats.draw_calls);
        max_p = max_p.max(stats.plate_instances);
        if i == 0 {
            // The whole city is not just ground.
            let px = map.renderer().read_pixels().expect("read back");
            let lit = px
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|c| {
                    c[..3]
                        .iter()
                        .zip(NIGHT_GROUND_SRGB)
                        .any(|(&a, b)| a.abs_diff(b) > 8)
                })
                .count();
            assert!(
                lit > (W * H / 20) as usize,
                "whole city frame nearly empty: {lit}"
            );
        }
    }
    println!(
        "{projection:?}: {} frames: max {max_i} instances, {max_d} draw calls, {max_p} plates",
        cameras.len()
    );
}
