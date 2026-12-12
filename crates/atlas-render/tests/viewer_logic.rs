//! The viewer's pure logic (story #39): argument parsing, zoom limits that
//! follow the city's size, and the lens sets. No GPU is needed.

#[path = "../examples/scene_glue/mod.rs"]
mod scene_glue;

use atlas_render::MapCamera;
use glam::DVec2;
use scene_glue::{MIN_VIEW_DISTANCE, ZoomLimits, build_scene, heat, parse_args};

fn args(a: &[&str]) -> Result<scene_glue::ViewerArgs, String> {
    parse_args(&a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>())
}

#[test]
fn good_arguments_parse() {
    let d = args(&[]).unwrap();
    assert_eq!(d.buildings, 1_000_000);
    let a = args(&["--buildings", "20_000", "--seed", "0x10", "--no-vsync"]).unwrap();
    assert_eq!((a.buildings, a.seed, a.no_vsync), (20_000, 16, true));
    assert_eq!(d.frame_cap, atlas_render::FrameCap::Display);
    assert!(!d.reduced_motion);
    let c = args(&["--frame-cap", "30", "--reduced-motion"]).unwrap();
    assert_eq!(c.frame_cap, atlas_render::FrameCap::Hz30);
    assert!(c.reduced_motion);
    assert_eq!(
        args(&["--frame-cap", "display"]).unwrap().frame_cap,
        atlas_render::FrameCap::Display
    );
}

#[test]
fn bad_arguments_are_errors_not_panics() {
    for bad in [
        &["--buildings", "abc"][..],
        &["--buildings", "-5"],
        &["--buildings", "0"],
        &["--buildings", "4294967296"],
        &["--buildings"],
        &["--seed", "xyz"],
        &["--seed", "0xZZ"],
        &["--bogus"],
        &["--frame-cap"],
        &["--frame-cap", "90"],
    ] {
        assert!(args(bad).is_err(), "{bad:?} should be rejected");
    }
}

fn corners(min: DVec2, max: DVec2) -> [DVec2; 4] {
    [min, max, DVec2::new(min.x, max.y), DVec2::new(max.x, min.y)]
}

/// The viewer's 1,000,000-building city: fit puts the whole extent inside the
/// viewport and fills a sensible share of it; the far limit keeps the city
/// at least a quarter of the screen height; the near limit is street level.
#[test]
fn fit_and_limits_on_the_million_building_city() {
    let built = build_scene(1_000_000, atlas_layout::SyntheticParams::default().seed);
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    let (min, max) = (DVec2::new(0.0, -h), DVec2::new(w, 0.0));
    for (vw, vh) in [(1280, 800), (2560, 1440), (800, 1200)] {
        let mut cam = MapCamera::default();
        cam.set_viewport(vw, vh);
        let limits = ZoomLimits::for_city(&cam, min, max);
        cam.fit(min, max);
        limits.apply(&mut cam);
        let pts: Vec<DVec2> = corners(min, max)
            .iter()
            .map(|c| cam.project(c.extend(0.0)).unwrap())
            .collect();
        for p in &pts {
            assert!(p.x >= 0.0 && p.x <= cam.viewport.x && p.y >= 0.0 && p.y <= cam.viewport.y);
        }
        let span = |f: fn(&DVec2) -> f64, side: f64| {
            let (lo, hi) = pts
                .iter()
                .map(f)
                .fold((f64::MAX, f64::MIN), |(l, u), v| (l.min(v), u.max(v)));
            (hi - lo) / side
        };
        let share = span(|p| p.x, cam.viewport.x).max(span(|p| p.y, cam.viewport.y));
        assert!(share > 0.4, "fit fills only {share:.2} of the viewport");

        // Zoom all the way out: the city stays a sensible size.
        for _ in 0..200 {
            let c = cam.viewport * 0.5;
            limits.zoom_about(&mut cam, c, 1.25);
        }
        assert_eq!(cam.distance, limits.max);
        let a = cam.project(min.extend(0.0)).unwrap();
        let b = cam.project(max.extend(0.0)).unwrap();
        assert!((a - b).length() > 0.2 * cam.viewport.y, "city is a speck");

        // Zoom all the way in: stays at street level.
        for _ in 0..200 {
            let c = cam.viewport * 0.5;
            limits.zoom_about(&mut cam, c, 0.8);
        }
        assert_eq!(cam.distance, MIN_VIEW_DISTANCE);
    }
}

/// Zooming off-centre at a limit leaves the camera exactly where it is.
#[test]
fn zoom_at_a_limit_does_not_pan() {
    let mut cam = MapCamera::default();
    let limits = ZoomLimits::for_city(&cam, DVec2::ZERO, DVec2::new(2000.0, 2000.0));
    cam.fit(DVec2::ZERO, DVec2::new(2000.0, 2000.0));
    let cursor = DVec2::new(200.0, 150.0);
    for _ in 0..100 {
        limits.zoom_about(&mut cam, cursor, 1.25);
    }
    let at_max = cam;
    limits.zoom_about(&mut cam, cursor, 1.25);
    assert_eq!(cam, at_max);
    for _ in 0..200 {
        limits.zoom_about(&mut cam, cursor, 0.8);
    }
    let at_min = cam;
    limits.zoom_about(&mut cam, cursor, 0.8);
    assert_eq!(cam, at_min);
    assert_eq!(cam.distance, limits.min);
}

#[test]
fn limits_scale_with_city_size() {
    let cam = MapCamera::default();
    let small = ZoomLimits::for_city(&cam, DVec2::ZERO, DVec2::new(100.0, 100.0));
    let big = ZoomLimits::for_city(&cam, DVec2::ZERO, DVec2::new(10_000.0, 10_000.0));
    assert!(big.max > small.max * 50.0);
    assert!(small.max >= small.min);
}

#[test]
fn lens_sets_differ_for_typical_heights() {
    // Heights of the generated city are mostly a few cells.
    let colours: Vec<u32> = [1.0, 2.0, 4.0, 8.0, 16.0, 40.0].map(heat).to_vec();
    for pair in colours.windows(2) {
        assert_ne!(pair[0], pair[1]);
    }
}
