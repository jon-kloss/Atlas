//! Labels on the map (#111): placement time over the scripted path on the
//! 1,000,000-building city with the bundled fonts measuring, and the map
//! drawing them within the caps.
//!
//! The map test skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`.

mod common;

use std::time::Instant;

use atlas_layout::{SyntheticParams, generate};
use atlas_render::labels::FontMeasure;
use atlas_render::synthetic::{synthetic_floors, synthetic_scene};
use atlas_render::{
    MapCamera, MapRenderer, PhysicalSize, RenderError, RenderTarget, Renderer, RendererOptions,
    view_of,
};
use atlas_scene::{
    BUDGET_US_LABELS, Budget, Caps, DEFAULT_FRAMES, Focus, LabelFrame, LabelKind, LabelParams,
    Labeler, LodParams, SceneData, SceneInput, Selection, Shape, SyntheticLabels, ZoomLevel,
    ZoomState, opening_level, poses, probe, select, synthetic_input, synthetic_unit_count,
};
use glam::DVec2;

fn camera(p: &atlas_scene::CameraPose) -> MapCamera {
    let mut c = MapCamera {
        target: DVec2::from(p.target),
        distance: p.distance,
        heading: p.heading,
        tilt: p.tilt,
        ..MapCamera::default()
    };
    c.set_viewport(2560, 1440);
    c
}

fn pct(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// Placement time per frame over the scripted path, 2560 x 1440, with the
/// clock budget and with no budget at all.
#[test]
#[ignore = "timing: run in release"]
fn placement_p99_under_half_a_millisecond() {
    let seed = SyntheticParams::default().seed;
    let city = generate(&SyntheticParams {
        buildings: 1_000_000,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        64,
    );
    let height = |c: u32, s: Shape, i: u32| {
        scene.buildings(scene.chunk_index(c).unwrap() as u32, s)[i as usize].height
    };
    let lod = LodParams::default();
    for timed in [true, false] {
        let mut prev: Option<Selection> = None;
        let mut zoom = ZoomState::new(opening_level(scene.building_count()));
        let mut labeler = Labeler::new(LabelParams::default());
        let mut times = Vec::new();
        let mut per_level: [(usize, Vec<f64>); 5] = Default::default();
        let (mut cut, mut empty_cut, mut labels) = (0, 0, 0usize);
        for (i, p) in poses(city.extent, DEFAULT_FRAMES).iter().enumerate() {
            let cam = camera(p);
            let view = view_of(&cam);
            let sel = select(&scene, &view, Caps::default(), &lod, prev.as_ref());
            let now_ms = i as f64 * 1000.0 / 60.0;
            let frame = LabelFrame {
                scene: &scene,
                view: &view,
                view_proj: cam.view_proj_f64().to_cols_array_2d(),
                selection: &sel,
                level: zoom.level(),
                height: &height,
                focus: Focus::default(),
                now_ms,
                version: 1,
                floors: None,
            };
            let start = Instant::now();
            let now_us = || start.elapsed().as_micros() as u64;
            let budget = if timed {
                Budget::Clock {
                    now_us: &now_us,
                    limit_us: BUDGET_US_LABELS,
                }
            } else {
                Budget::Steps(u32::MAX)
            };
            let n = labeler
                .place(&frame, &SyntheticLabels, &FontMeasure, budget)
                .len();
            let t = start.elapsed().as_secs_f64() * 1e3;
            times.push(t);
            let l = &mut per_level[zoom.level().number() as usize - 1];
            l.0 += n;
            l.1.push(t);
            labels += n;
            let st = labeler.stats();
            if st.cut_off {
                cut += 1;
                if n == 0 {
                    empty_cut += 1;
                }
            }
            assert!(n <= 60);
            let pr = probe(&scene, &view, &sel, height);
            zoom.update(&pr, now_ms, lod.min_dwell_ms);
            prev = Some(sel);
        }
        let frames = times.len();
        let mean = times.iter().sum::<f64>() / frames as f64;
        let p50 = pct(&mut times, 0.5);
        let p99 = pct(&mut times, 0.99);
        let max = pct(&mut times, 1.0);
        println!(
            "{}: {frames} frames, mean {mean:.3} ms, p50 {p50:.3} ms, p99 {p99:.3} ms, max {max:.3} ms, \
             {:.1} labels per frame, {cut} frames cut off ({empty_cut} of them empty)",
            if timed { "0.5 ms budget" } else { "no budget" },
            labels as f64 / frames as f64,
        );
        for (n, (count, t)) in per_level.iter_mut().enumerate() {
            if t.is_empty() {
                continue;
            }
            let f = t.len();
            println!(
                "  {}: {f} frames, {:.1} labels per frame, p50 {:.3} ms, p99 {:.3} ms",
                ZoomLevel::ALL[n],
                *count as f64 / f as f64,
                pct(t, 0.5),
                pct(t, 0.99)
            );
        }
        if timed {
            assert!(p99 < 0.5, "p99 {p99:.3} ms");
            assert_eq!(empty_cut, 0, "a cut-off frame had no labels");
        }
    }
}

fn renderer_or_skip() -> Option<Renderer> {
    match Renderer::new_blocking(
        RenderTarget::Offscreen,
        PhysicalSize::new(256, 144),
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

/// The map places labels for the level in force on the 1,000,000-building
/// city and draws them as text within 200 draw calls; fades keep it
/// drawing, then it idles; under reduced motion it idles at once.
#[test]
fn map_draws_labels_within_the_caps() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    // No floor table here: with it, the 1,000,000-building map ran out of
    // memory on the Windows CI adapter. Floors: the test below.
    let built = synthetic_scene(1_000_000, SyntheticParams::default().seed);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    map.set_label_source(Some(Box::new(SyntheticLabels)));
    // Bound placement by candidates tried, not by the 0.5 ms clock (#343): on
    // a loaded machine the clock cuts a frame short, so a label that an
    // earlier frame left out first appears in a later one and is still
    // fading when the test expects the map to be idle.
    map.set_label_steps(Some(u32::MAX));
    let caps = Caps::default();
    let path = poses(built.extent, DEFAULT_FRAMES);
    let mut levels = std::collections::BTreeSet::new();
    let mut with_labels = 0;
    let mut rest = 0;
    for (i, p) in path.iter().enumerate().step_by(30) {
        let cam = camera(p);
        let now = i as f64 * 1000.0 / 60.0;
        let frame = map.frame(&cam, now);
        let stats = frame.render;
        assert!(stats.draw_calls <= caps.draw_calls, "frame {i}: {stats:?}");
        assert!(frame.selection.draw_calls <= caps.draw_calls - 2);
        assert!(map.labels().len() <= 60);
        if !map.labels().is_empty() {
            with_labels += 1;
            rest = i;
            assert!(stats.glyphs > 0, "frame {i}: labels but no glyphs");
        }
        if let Some(z) = map.zoom_level() {
            levels.insert(z);
        }
    }
    println!("levels {levels:?}, {with_labels} frames with labels");
    assert!(with_labels > 0);
    assert!(levels.len() >= 3);

    // At rest, with fresh labels: once the fades end, no more frames are
    // needed. The jump to this camera starts cross-fades and level changes
    // of its own (#112): let those settle first, so only label fades run.
    let cam = camera(&path[rest]);
    let mut t = 90_000.0;
    for _ in 0..200 {
        map.frame(&cam, t);
        t += 50.0;
        if !map.needs_frame(t, false) {
            break;
        }
    }
    assert!(!map.needs_frame(t, false), "the map settles at rest");
    map.set_label_source(Some(Box::new(SyntheticLabels)));
    let t0 = 100_000.0;
    map.frame(&cam, t0);
    assert!(!map.labels().is_empty());
    assert!(map.needs_frame(t0 + 1.0, false), "labels fade in");
    map.frame(&cam, t0 + 200.0);
    map.frame(&cam, t0 + 400.0);
    assert!(!map.needs_frame(t0 + 401.0, false), "idle once faded");
    // Caller text is kept alongside the labels, and labels can go off.
    map.draw_text(&[atlas_render::TextItem::new(
        "fixed",
        atlas_render::TextAnchor::Screen(glam::Vec2::new(10.0, 20.0)),
        16.0,
    )]);
    let n = map.labels().len();
    let with = map.frame(&cam, t0 + 500.0).render.glyphs;
    map.set_label_source(None);
    let without = map.frame(&cam, t0 + 600.0).render.glyphs;
    assert_eq!(without, 5, "only the fixed text");
    assert!(n == 0 || with > without);

    // Reduced motion: labels appear at full alpha and nothing keeps the
    // map drawing.
    map.animations_mut().set_reduced_motion(true);
    map.set_label_source(Some(Box::new(SyntheticLabels)));
    let glyphs = map.frame(&cam, t0 + 700.0).render.glyphs;
    assert!(!map.labels().is_empty());
    assert!(
        glyphs > 5,
        "the caller's text stays when labels come back on"
    );
    assert!(map.labels().iter().all(|l| l.alpha == 1.0));
    assert!(
        !map.needs_frame(t0 + 701.0, false),
        "no fade under reduced motion"
    );

    // The text scale (SDD 17.4) and the display scale size the labels as
    // placed, so placement matches what is drawn.
    map.renderer_mut().set_text_scale(2.0);
    map.set_label_display_scale(1.5);
    map.frame(&cam, t0 + 800.0);
    assert!(!map.labels().is_empty());
    for l in map.labels() {
        assert!((l.size_px - l.key.kind.size_px() * 3.0).abs() < 1e-3);
    }
}

/// Two draws are kept for text only while labels are on: with labels off
/// and no text, selection may use the whole cap.
#[test]
fn text_draws_are_reserved_only_with_labels_on() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(100_000, 3);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    // The draws a pick may take (#109) and the post passes (tone map and
    // bloom, #114) are always kept back on top.
    let post = map.renderer().post_draw_calls();
    let tight = Caps {
        draw_calls: 7 + post + atlas_render::PICK_MAX_DRAWS,
        ..Caps::default()
    };
    map.set_caps(tight);
    let path = poses(built.extent, DEFAULT_FRAMES);
    let (mut off_max, mut on_max) = (0, 0);
    for p in path.iter().step_by(60) {
        let cam = camera(p);
        map.set_label_source(None);
        let off = map.frame(&cam, 0.0);
        assert_eq!(off.render.text_draw_calls, 0);
        off_max = off_max.max(off.selection.draw_calls);
        map.set_label_source(Some(Box::new(SyntheticLabels)));
        let on = map.frame(&cam, 0.0);
        assert!(
            on.selection.draw_calls <= tight.draw_calls - 2 - post - atlas_render::PICK_MAX_DRAWS
        );
        assert!(on.render.draw_calls <= tight.draw_calls);
        on_max = on_max.max(on.selection.draw_calls);
    }
    println!("selection draws: labels off up to {off_max}, on up to {on_max}");
    // Selection gets the two text draws back when labels are off.
    assert_eq!(off_max, on_max + 2, "labels off: no draws kept for text");
}

/// The 2D map (#115): an orthographic top-down camera places labels on
/// screen without overlap, plates at Systems and Modules and file names at
/// Files. Floors have no facade to sit on in 2D, so floor labels do not
/// show there.
#[test]
fn labels_place_in_the_2d_map() {
    let built = synthetic_scene(100_000, 3);
    let snap = built
        .batches
        .iter()
        .rev()
        .flat_map(|b| b.diffs.iter().rev())
        .find_map(|d| match d {
            atlas_scene::SceneDiff::Snapshot(s) => Some(s.data.clone()),
            _ => None,
        })
        .expect("the last snapshot, with buildings");
    let scene = &*snap;
    let height = |c: u32, s: Shape, i: u32| {
        scene.buildings(scene.chunk_index(c).unwrap() as u32, s)[i as usize].height
    };
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    for (level, distance) in [
        (ZoomLevel::Systems, w.max(h) * 1.2),
        (ZoomLevel::Modules, w.max(h) * 0.2),
        (ZoomLevel::Files, 120.0),
        (ZoomLevel::Symbols, 20.0),
    ] {
        let mut cam = MapCamera {
            target: DVec2::new(w * 0.5, -h * 0.5),
            distance,
            heading: 0.4,
            projection: atlas_render::Projection::TopDown,
            ..MapCamera::default()
        };
        cam.set_viewport(2560, 1440);
        let view = view_of(&cam);
        let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
        let frame = LabelFrame {
            scene,
            view: &view,
            view_proj: cam.view_proj_f64().to_cols_array_2d(),
            selection: &sel,
            level,
            height: &height,
            focus: Focus::default(),
            now_ms: 0.0,
            version: 1,
            floors: None,
        };
        let mut labeler = Labeler::new(LabelParams::default());
        let labels = labeler
            .place(
                &frame,
                &SyntheticLabels,
                &FontMeasure,
                Budget::Steps(u32::MAX),
            )
            .to_vec();
        println!("2D {level}: {} labels", labels.len());
        assert!(labels.len() <= 60);
        for (i, a) in labels.iter().enumerate() {
            assert!(a.key.kind.shown_at(level));
            let r = a.rect;
            assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[2] <= 2560.0 && r[3] <= 1440.0);
            for b in &labels[i + 1..] {
                let o = b.rect;
                assert!(!(r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3]));
            }
        }
        match level {
            ZoomLevel::Symbols => assert!(
                labels.iter().all(|l| l.key.kind == LabelKind::Badge),
                "no facades in 2D"
            ),
            _ => assert!(!labels.is_empty(), "2D {level}: no labels"),
        }
    }
}

/// Labels draw on both paths (#113): HDR with 4x MSAA, text after the tone
/// map, and the M0 path. The label pixels change the image, and scene,
/// text and tone-map draws together stay within 200.
#[test]
fn labels_draw_on_both_quality_paths() {
    let _gpu = common::gpu_lock();
    let built = synthetic_scene(100_000, 3);
    for quality in [
        atlas_render::RenderQuality::HIGH,
        atlas_render::RenderQuality::LOW,
    ] {
        let renderer = match Renderer::new_blocking(
            RenderTarget::Offscreen,
            PhysicalSize::new(640, 360),
            RendererOptions {
                quality,
                ..RendererOptions::default()
            },
        ) {
            Ok(r) => r,
            Err(e @ (RenderError::NoAdapter(_) | RenderError::RequestDevice(_))) => {
                if std::env::var("ATLAS_REQUIRE_ADAPTER").as_deref() == Ok("1") {
                    panic!("ATLAS_REQUIRE_ADAPTER=1 but no usable adapter: {e}");
                }
                println!("skipped: no adapter ({e})");
                return;
            }
            Err(e) => panic!("renderer failed to start: {e}"),
        };
        let mut map = MapRenderer::new(renderer);
        for b in &built.batches {
            map.apply(b, 0.0).unwrap();
        }
        let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
        let mut cam = MapCamera {
            target: DVec2::new(w * 0.5, -h * 0.5),
            distance: w.max(h) * 0.9,
            tilt: 0.3,
            ..MapCamera::default()
        };
        cam.set_viewport(640, 360);
        map.set_label_source(None);
        map.frame(&cam, 0.0);
        let plain = map.renderer().read_pixels().unwrap();
        map.set_label_source(Some(Box::new(SyntheticLabels)));
        // Past the fade-in, so the labels are drawn at full alpha.
        map.frame(&cam, 1000.0);
        let stats = map.frame(&cam, 2000.0);
        let drawn = map.renderer().quality();
        assert!(!map.labels().is_empty(), "{drawn:?}: no labels");
        assert!(stats.render.glyphs > 0 && stats.render.text_draw_calls > 0);
        assert!(stats.render.draw_calls <= 200, "{drawn:?}: {stats:?}");
        assert!(
            stats.selection.draw_calls + 2 + map.renderer().post_draw_calls() <= 200,
            "{drawn:?}: text and tone map draws not kept"
        );
        let labelled = map.renderer().read_pixels().unwrap();
        let changed = plain
            .as_chunks::<4>()
            .0
            .iter()
            .zip(labelled.as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count();
        println!(
            "{drawn:?}: {} labels, {changed} pixels changed, {} draws",
            map.labels().len(),
            stats.render.draw_calls
        );
        assert!(changed > 100, "{drawn:?}: labels left the image unchanged");
    }
}

/// [`SyntheticLabels`] that takes 200 µs per label text: a machine too
/// slow, or too loaded, for the 0.5 ms placement budget.
struct SlowLabels;

impl atlas_scene::LabelSource for SlowLabels {
    fn id(&self, kind: LabelKind, index: u32) -> u64 {
        SyntheticLabels.id(kind, index)
    }
    fn text(&self, target: atlas_scene::LabelTarget, out: &mut String) {
        std::thread::sleep(std::time::Duration::from_micros(200));
        SyntheticLabels.text(target, out);
    }
    fn floors(&self, file: u32, out: &mut Vec<atlas_scene::Floor>) {
        SyntheticLabels.floors(file, out);
    }
}

/// A slow frame cuts placement off under the clock budget; with a step
/// budget every candidate is tried and the labels are those of a fast
/// machine, so screenshots do not depend on the runner's load (#286).
#[test]
fn a_step_budget_places_the_same_labels_however_slow_the_frame() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(100_000, 3);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    // Frame 600 of the scripted path, as the path-0600 screenshot.
    let cam = camera(&poses(built.extent, DEFAULT_FRAMES)[600]);
    map.animations_mut().set_reduced_motion(true);
    // Settle the zoom level first, as the screenshots do.
    for i in 0..5 {
        map.frame(&cam, f64::from(i) * 1000.0);
    }
    let place = |map: &mut MapRenderer, source: Box<dyn atlas_scene::LabelSource + Send>| {
        // A fresh source each time: nothing kept from the run before.
        map.set_label_source(Some(source));
        map.frame(&cam, 5000.0);
        let keys: Vec<_> = map.labels().iter().map(|l| l.key).collect();
        (map.label_stats(), keys)
    };

    // The clock budget (the app's): the slow source is cut off.
    let (clock, clock_keys) = place(&mut map, Box::new(SlowLabels));
    assert!(clock.cut_off, "{clock:?}");
    assert!(
        clock.candidates > atlas_scene::labels::MIN_TRIES as u32,
        "too few candidates to show a cut-off: {clock:?}"
    );

    // The step budget: nothing cut off, and the slow source places what
    // the fast one does.
    map.set_label_steps(Some(u32::MAX));
    let (fast, fast_keys) = place(&mut map, Box::new(SyntheticLabels));
    let (slow, slow_keys) = place(&mut map, Box::new(SlowLabels));
    assert!(!fast.cut_off && !slow.cut_off, "{fast:?} {slow:?}");
    assert_eq!(slow_keys, fast_keys);
    assert!(slow.tried > clock.tried, "{slow:?} {clock:?}");
    assert!(clock_keys.iter().all(|k| slow_keys.contains(k)));
    assert!(slow.elapsed_us > 0, "placement timed under steps: {slow:?}");

    // Back to the clock.
    map.set_label_steps(None);
    let (again, _) = place(&mut map, Box::new(SlowLabels));
    assert!(again.cut_off, "{again:?}");
}

/// Floor labels sit on the facade floors the map draws (#107): they show
/// only in frames that draw floors.
#[test]
fn floor_labels_follow_the_map_floors() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let seed = SyntheticParams::default().seed;
    let mut built = synthetic_scene(100_000, seed);
    let floors = synthetic_floors(&mut built, seed);
    let mut map = MapRenderer::new(renderer);
    for b in built.batches.iter().chain(&floors) {
        map.apply(b, 0.0).unwrap();
    }
    map.set_label_source(Some(Box::new(SyntheticLabels)));
    let mut floor_frames = 0;
    for (i, p) in poses(built.extent, DEFAULT_FRAMES)
        .iter()
        .enumerate()
        .step_by(5)
    {
        let now = i as f64 * 1000.0 / 60.0;
        map.frame(&camera(p), now);
        let floor_labels = map.labels().iter().any(|l| {
            matches!(
                l.key.kind,
                LabelKind::Symbol | LabelKind::Signature | LabelKind::LineNumber
            )
        });
        if floor_labels {
            floor_frames += 1;
            // The factor drawn with this frame (it cross-fades at a switch).
            assert!(
                map.renderer().floors_factor() > 0.0,
                "frame {i}: floor labels without floors"
            );
        }
    }
    println!("{floor_frames} frames with floor labels");
    assert!(floor_frames > 0, "no floor labels on the drawn floors");
}
