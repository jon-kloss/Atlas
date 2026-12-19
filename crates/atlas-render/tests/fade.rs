//! Level-of-detail cross-fades on a real adapter (#112):
//!
//! - the ordered dither shares a fading tile's pixels between its old and
//!   new form: a share `t` shows the new one, the rest the old, and no pixel
//!   inside both footprints shows the ground;
//! - over the scripted path through `MapRenderer` the renderer's own counts
//!   stay within 4,000 instances and 200 draw calls in every frame, fades
//!   included;
//! - a fade ends 200 ms after it starts and the loop then goes idle; with
//!   reduced motion nothing fades;
//! - a zoom-level switch held back by the 200 ms minimum stay still happens
//!   on a still camera (the loop keeps drawing until it has).
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. A software
//! adapter (Mesa lavapipe) is enough; nothing is timed.

mod common;

use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    BatchFade, BlockInstance, BlockRole, Bloom, BuildingBatch, BuildingInstance, MapCamera,
    MapRenderer, NIGHT_GROUND_SRGB, PhysicalSize, Projection, RenderError, RenderQuality,
    RenderTarget, Renderer, RendererOptions, Shape, pack_rgba,
};
use atlas_scene::{Caps, DEFAULT_FRAMES, ZoomLevel, poses};
use glam::{DVec2, DVec3};

const W: u32 = 128;
const H: u32 = 128;
const SEED: u64 = 0x5EED;
const FRAME_MS: f64 = 1000.0 / 60.0;

thread_local! {
    /// Projection of the cameras a test builds (the 2D map test sets it).
    static PROJECTION: std::cell::Cell<Projection> = const {
        std::cell::Cell::new(Projection::Perspective)
    };
}

fn renderer_or_skip(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(w, h),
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

fn camera(target: DVec2, distance: f64, heading: f64, tilt: f64, w: u32, h: u32) -> MapCamera {
    let mut c = MapCamera {
        target,
        distance,
        heading,
        tilt,
        projection: PROJECTION.with(|p| p.get()),
        ..MapCamera::default()
    };
    c.set_viewport(w, h);
    c
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Px {
    Ground,
    Old,
    New,
    Other,
}

/// Old form red, new form blue; the ground is the night ground.
fn classify(c: &[u8; 4]) -> Px {
    let ground = c[..3]
        .iter()
        .zip(NIGHT_GROUND_SRGB)
        .all(|(&a, b)| a.abs_diff(b) <= 4);
    if ground {
        Px::Ground
    } else if c[0] > 40 && c[0] > 2 * c[2] {
        Px::Old
    } else if c[2] > 40 && c[2] > 2 * c[0] {
        Px::New
    } else {
        Px::Other
    }
}

/// Counts (old, new, ground, other) among the pixels where `mask` is set.
fn shares(px: &[u8], mask: &[bool]) -> [usize; 4] {
    let mut n = [0; 4];
    for (c, &m) in px.as_chunks::<4>().0.iter().zip(mask) {
        if m {
            n[classify(c) as usize] += 1;
        }
    }
    // Ground, Old, New, Other -> old, new, ground, other.
    [n[1], n[2], n[0], n[3]]
}

/// Draws `old` and `new` (two batches over the same footprint) at fade
/// progress `t` and checks how the pixels are shared.
fn check_dither(r: &mut Renderer, cam: &MapCamera, old: BuildingBatch, new: BuildingBatch) {
    // The footprint: every pixel the old form covers drawn solid.
    let solid = |b: &BuildingBatch| BuildingBatch {
        fade: BatchFade::Solid,
        ..b.clone()
    };
    r.render(cam, &[solid(&old)]);
    let px = r.read_pixels().unwrap();
    let mask: Vec<bool> = px
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| classify(c) != Px::Ground)
        .collect();
    let area = mask.iter().filter(|&&m| m).count();
    assert!(area > (W * H / 8) as usize, "footprint too small: {area}");

    for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let batches = [
            BuildingBatch {
                fade: BatchFade::Out(t),
                ..old.clone()
            },
            BuildingBatch {
                fade: BatchFade::In(t),
                ..new.clone()
            },
        ];
        let stats = r.render(cam, &batches);
        assert_eq!(stats.skipped, None);
        // Ground, two batches, and the tone map with HDR (#113).
        assert_eq!(stats.draw_calls, 3 + stats.post_draw_calls);
        let [o, n, g, x] = shares(&r.read_pixels().unwrap(), &mask);
        assert_eq!(g, 0, "t {t}: {g} holes to the ground in the footprint");
        assert_eq!(x, 0, "t {t}: {x} pixels neither form");
        let share = n as f64 / area as f64;
        assert!(
            (share - f64::from(t)).abs() <= 0.05,
            "t {t}: new form on {share:.3} of the footprint ({o} old, {n} new)"
        );
        println!("t {t}: {o} old, {n} new of {area}");
    }
}

#[test]
fn dither_shares_the_pixels_of_a_fading_tile() {
    let _gpu = common::gpu_lock();
    let Some(mut r) = renderer_or_skip(W, H) else {
        return;
    };
    // The footprint is classified pixel by pixel; Night's bloom (#114)
    // would tint the ground around it and blend neighbouring dither
    // pixels, which is its job, not the dither's.
    r.set_quality(RenderQuality {
        bloom: Bloom::Off,
        ..r.requested_quality()
    });
    let red = pack_rgba(220, 30, 30, 255);
    let blue = pack_rgba(30, 30, 220, 255);
    let cam = camera(DVec2::new(5.0, 5.0), 24.0, 0.0, 0.0, W, H);

    // Merged blocks: the old form a block, the new form another of the
    // same footprint (the blocks pipeline).
    let block = |c| BlockInstance {
        local_xy: [0.0, 0.0],
        size: [10.0, 10.0],
        height_a: 1.0,
        height_b: 1.0,
        color_a: c,
        color_b: c,
        id: 0,
    };
    let blocks = r.upload_blocks(&[block(red), block(blue)], BlockRole::Merged);
    let batch = |buffer, i: u32| BuildingBatch {
        buffer,
        origin: DVec3::ZERO,
        instances: i..i + 1,
        shape: Shape::Tower,
        fade: BatchFade::Solid,
    };
    check_dither(&mut r, &cam, batch(blocks, 0), batch(blocks, 1));

    // Buildings: the old form a block, the new form a building on the same
    // plot, taller, so the two differ in depth (the buildings pipeline).
    let tower = BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: 10.0,
        height_a: 3.0,
        height_b: 3.0,
        color_a: blue,
        color_b: blue,
        flags: 0,
        strip: 0,
        id: 0,
    };
    let towers = r.upload_instances(&[tower]);
    // The building is inset on its plot: the footprint of the old form is
    // taken from the block, so compare only where the building stands by
    // making the block the inset plot.
    let inset = atlas_render::PLOT_INSET * 10.0;
    let plot = BlockInstance {
        local_xy: [inset, inset],
        size: [10.0 - 2.0 * inset, 10.0 - 2.0 * inset],
        ..block(red)
    };
    let plots = r.upload_blocks(&[plot], BlockRole::Merged);
    check_dither(&mut r, &cam, batch(plots, 0), batch(towers, 0));
}

/// Flies `map` from `from` to `to` cells away over `frames` frames at 60
/// frames a second from `start`, checking the caps in every frame. Returns
/// the clock after the last frame and how many frames drew a fade.
fn fly(
    map: &mut MapRenderer,
    centre: DVec2,
    (from, to): (f64, f64),
    frames: u32,
    start: f64,
) -> (f64, u32) {
    let caps = Caps::default();
    let mut now = start;
    let mut fading = 0;
    for i in 0..=frames {
        let k = f64::from(i) / f64::from(frames);
        let d = from * (to / from).powf(k);
        let cam = camera(centre, d, 0.3, 0.7, 2560, 1440);
        let f = map.frame(&cam, now);
        assert_eq!(f.render.skipped, None);
        assert_eq!(f.mismatched, 0);
        assert!(f.render.instances <= caps.instances, "{:?}", f.render);
        assert!(f.render.draw_calls <= caps.draw_calls, "{:?}", f.render);
        assert_eq!(f.render.instances, f.selection.instances);
        assert_eq!(
            f.render.draw_calls,
            f.selection.draw_calls + f.render.post_draw_calls
        );
        let fades = map.batches().iter().any(|b| b.fade != BatchFade::Solid);
        assert_eq!(fades, f.selection.fades > 0);
        fading += u32::from(fades);
        now += FRAME_MS;
    }
    (now, fading)
}

fn loaded_map(buildings: u32) -> (MapRenderer, DVec2) {
    let renderer = renderer_or_skip(256, 144).expect("checked by the caller");
    let built = synthetic_scene(buildings, SEED);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    (map, DVec2::new(w * 0.5, -h * 0.5))
}

#[test]
fn fades_end_after_200_ms_and_the_loop_goes_idle() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    let (mut map, centre) = loaded_map(20_000);
    let (_, fading) = fly(&mut map, centre, (3_000.0, 40.0), 60, 1_000.0);
    assert!(fading > 0, "no frame faded");

    // Zoom in again until a fade starts, then stop the camera there.
    let caps = Caps::default();
    let mut now = 10_000.0;
    let mut d = 3_000.0;
    let mut cam = camera(centre, d, 0.3, 0.7, 2560, 1440);
    map.frame(&cam, now);
    loop {
        now += FRAME_MS;
        d *= 0.95;
        assert!(d > 10.0, "no fade started");
        cam = camera(centre, d, 0.3, 0.7, 2560, 1440);
        if map.frame(&cam, now).selection.fades_started > 0 {
            break;
        }
    }
    let mut started = now;
    let mut last_fade = started;
    now += FRAME_MS;
    let stop = now;
    while map.needs_frame(now, false) {
        let f = map.frame(&cam, now);
        // Hysteresis may still move the target on the first still frame;
        // after that nothing new starts.
        if f.selection.fades_started > 0 {
            assert!(now - stop < FRAME_MS, "a still camera keeps changing");
            started = now;
        }
        assert!(f.render.instances <= caps.instances);
        assert!(f.render.draw_calls <= caps.draw_calls);
        if f.selection.fades > 0 {
            last_fade = now;
        }
        now += FRAME_MS;
        assert!(now - started < 1_000.0, "never went idle");
    }
    // The last fades drew from their start until less than 200 ms later;
    // the frame after that shows the end state.
    assert!(
        last_fade - started < 200.0 && last_fade - started >= 200.0 - FRAME_MS,
        "fading {} ms",
        last_fade - started
    );
    assert!(map.batches().iter().all(|b| b.fade == BatchFade::Solid));
    assert!(!map.needs_frame(now + 5_000.0, false));
    println!(
        "fade drawn for {:.0} ms; idle {:.0} ms after it started",
        last_fade - started,
        now - started
    );
}

#[test]
fn reduced_motion_draws_no_fade() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    let (mut map, centre) = loaded_map(20_000);
    map.animations_mut().set_reduced_motion(true);
    let (now, fading) = fly(&mut map, centre, (3_000.0, 40.0), 60, 1_000.0);
    assert_eq!(fading, 0);
    let f = map.last_stats();
    assert!(f.floors == 0.0 || f.floors == 1.0, "floors {}", f.floors);
    assert_eq!(f.selection.popped, 0);
    // Only the minimum stay of the zoom level may still ask for frames; no
    // fade does.
    let mut t = now;
    while map.needs_frame(t, false) {
        map.frame(&camera(centre, 40.0, 0.3, 0.7, 2560, 1440), t);
        assert_eq!(map.last_stats().selection.fades, 0);
        t += FRAME_MS;
        assert!(t - now <= 250.0);
    }
}

/// The gap left by #100: a switch held back by the minimum stay, then a
/// still camera. The loop keeps drawing until the stay is over and the
/// level settles.
#[test]
fn a_held_zoom_switch_settles_on_a_still_camera() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    let (mut map, centre) = loaded_map(4_000);
    let far = camera(centre, 50_000.0, 0.0, 0.0, 2560, 1440);
    let near = camera(centre, 8.0, 0.0, 0.6, 2560, 1440);
    map.frame(&far, 0.0);
    assert_eq!(map.zoom_level(), Some(ZoomLevel::Systems));
    map.frame(&near, 16.0);
    let fine = map.zoom_level().unwrap();
    assert!(fine > ZoomLevel::Modules, "{fine:?}");
    // Straight back out, within the 200 ms stay: held.
    map.frame(&far, 32.0);
    assert_eq!(map.zoom_level(), Some(fine), "held by the minimum stay");
    // The camera stays far. The loop must keep asking for frames.
    let mut now = 33.0;
    let mut settled = None;
    assert!(map.needs_frame(now, false), "loop idles on a stale level");
    while map.needs_frame(now, false) {
        map.frame(&far, now);
        if settled.is_none() && map.zoom_level() == Some(ZoomLevel::Systems) {
            settled = Some(now);
        }
        now += FRAME_MS;
        assert!(now < 1_000.0, "never went idle");
    }
    let settled = settled.expect("the level settled");
    assert!(
        (216.0..216.0 + FRAME_MS + 1.0).contains(&settled),
        "settled at {settled}"
    );
    assert_eq!(map.zoom_level(), Some(ZoomLevel::Systems));
    println!("settled at {settled:.0} ms, idle at {now:.0} ms");
}

/// The acceptance run: the scripted path over the 1,000,000-building city
/// at 60 frames a second, through `MapRenderer` with fades. The renderer's
/// own counts stay within the caps in every frame.
#[test]
fn scripted_path_with_fades_keeps_the_caps_in_every_frame() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    let renderer = renderer_or_skip(256, 144).unwrap();
    let built = synthetic_scene(1_000_000, atlas_layout::SyntheticParams::default().seed);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let caps = Caps::default();
    let path = poses(built.extent, DEFAULT_FRAMES);
    let (mut max_i, mut max_d, mut fading, mut started, mut popped) = (0, 0, 0, 0u64, 0u64);
    for (i, p) in path.iter().enumerate() {
        let cam = camera(
            DVec2::from(p.target),
            p.distance,
            p.heading,
            p.tilt,
            2560,
            1440,
        );
        let f = map.frame(&cam, i as f64 * FRAME_MS);
        let (stats, sel) = (f.render, f.selection);
        assert_eq!(stats.skipped, None);
        assert_eq!(f.mismatched, 0, "frame {i}");
        assert!(stats.instances <= caps.instances, "frame {i}: {stats:?}");
        assert!(stats.draw_calls <= caps.draw_calls, "frame {i}: {stats:?}");
        assert_eq!(stats.instances, sel.instances, "frame {i}");
        assert_eq!(
            stats.draw_calls,
            sel.draw_calls + stats.post_draw_calls,
            "frame {i}"
        );
        max_i = max_i.max(stats.instances);
        max_d = max_d.max(stats.draw_calls);
        fading += u32::from(sel.fades > 0);
        started += u64::from(sel.fades_started);
        popped += u64::from(sel.popped);
    }
    println!(
        "{} frames: max {max_i} instances, {max_d} draw calls; {fading} frames fading, {started} fades, {popped} popped",
        path.len()
    );
}

/// The floors factor fades over 200 ms when the zoom level enters Symbols
/// and cuts with reduced motion.
#[test]
fn floors_fade_in_at_symbols() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    for reduced in [false, true] {
        let (mut map, centre) = loaded_map(4_000);
        map.animations_mut().set_reduced_motion(reduced);
        let far = camera(centre, 50_000.0, 0.0, 0.0, 2560, 1440);
        map.frame(&far, 0.0);
        assert_eq!(map.floors_factor(), 0.0);
        // Straight down to street level: Symbols or finer.
        let near = camera(centre, 3.0, 0.0, 0.6, 2560, 1440);
        let mut now = 1_000.0;
        map.frame(&near, now);
        assert!(map.zoom_level().unwrap() >= ZoomLevel::Symbols);
        if reduced {
            // The native shell wakes from the animation clock alone.
            assert!(map.animations().active(now));
            assert_eq!(map.renderer().floors_factor(), 0.0);
        }
        let start = now;
        let mut seen = vec![map.floors_factor()];
        now += FRAME_MS;
        while map.needs_frame(now, false) {
            map.frame(&near, now);
            seen.push(map.last_stats().floors);
            now += FRAME_MS;
            assert!(now - start < 1_000.0);
        }
        assert_eq!(*seen.last().unwrap(), 1.0, "{seen:?}");
        assert!(!map.needs_frame(now + 5_000.0, false));
        let between = seen.iter().filter(|&&f| f > 0.0 && f < 1.0).count();
        if reduced {
            assert_eq!(between, 0, "{seen:?}");
            assert_eq!(map.renderer().floors_factor(), 1.0);
            assert!(!map.animations().active(now));
        } else {
            assert!(between >= 10, "{seen:?}");
            assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        }
    }
}

/// The shell's order: `prepare` without a time, then `draw` at the frame's
/// time after an idle spell. Fades start at the draw time, not at the last
/// frame's.
#[test]
fn fades_start_at_the_draw_time_after_an_idle_spell() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    let (mut map, centre) = loaded_map(20_000);
    let mut d = 3_000.0;
    map.frame(&camera(centre, d, 0.3, 0.7, 2560, 1440), 0.0);
    let mut now = 5_000.0;
    loop {
        d *= 0.95;
        assert!(d > 10.0, "no fade started");
        let cam = camera(centre, d, 0.3, 0.7, 2560, 1440);
        map.prepare(&cam);
        let f = map.draw(&cam, now);
        if f.selection.fades_started > 0 {
            break;
        }
        now += 5_000.0;
    }
    // Drawn at `now`: the new fades are at their start, both forms drawn.
    let ins = map
        .batches()
        .iter()
        .filter_map(|b| match b.fade {
            BatchFade::In(t) => Some(t),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(ins.contains(&0.0), "{ins:?}");
    // One frame later they are still running, not over.
    let cam = camera(centre, d, 0.3, 0.7, 2560, 1440);
    map.prepare(&cam);
    let f = map.draw(&cam, now + FRAME_MS);
    assert!(
        f.selection.fades > 0,
        "fades ended at once: {:?}",
        f.selection
    );
    let running = map
        .batches()
        .iter()
        .any(|b| matches!(b.fade, BatchFade::In(t) if t > 0.0 && t < 0.2));
    assert!(running, "the fades did not carry on from the draw time");
    assert!(map.needs_frame(now + 100.0, false));
}

/// The same cross-fade in the 2D map (#115): fades start while zooming,
/// both forms are drawn within the caps, and they end and go idle.
#[test]
fn fades_work_in_the_2d_map() {
    let _gpu = common::gpu_lock();
    if renderer_or_skip(8, 8).is_none() {
        return;
    }
    PROJECTION.with(|p| p.set(Projection::TopDown));
    let (mut map, centre) = loaded_map(20_000);
    let (mut now, fading) = fly(&mut map, centre, (3_000.0, 40.0), 60, 1_000.0);
    assert!(fading > 0, "no frame faded in 2D");
    let cam = camera(centre, 40.0, 0.3, 0.7, 2560, 1440);
    assert_eq!(cam.projection, Projection::TopDown);
    let stop = now;
    while map.needs_frame(now, false) {
        map.frame(&cam, now);
        now += FRAME_MS;
        assert!(now - stop < 1_000.0, "never went idle");
    }
    assert!(map.batches().iter().all(|b| b.fade == BatchFade::Solid));
    PROJECTION.with(|p| p.set(Projection::Perspective));
    println!("2D: {fading} frames faded");
}
