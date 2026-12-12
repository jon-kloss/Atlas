//! Picking through the id buffer and the hover and selection highlight
//! (#109), offscreen on whatever adapter exists (Mesa lavapipe in CI, where
//! `ATLAS_REQUIRE_ADAPTER=1` makes a missing adapter fail).
//!
//! Nothing here waits for the GPU on the pick path: results are taken with
//! `take_picks` / `picked` between frames, which only poll. `read_pixels`
//! (which does wait) is used only to look at the highlight.

mod common;

use std::sync::Arc;

use atlas_render::synthetic::synthetic_scene;
use atlas_render::{
    BuildingBatch, BuildingInstance, MapCamera, MapRenderer, PICK_MAX_DRAWS, PICK_SLOTS,
    PhysicalSize, PickMode, PickResult, RawPick, RenderError, RenderTarget, Renderer,
    RendererOptions, Shape, Theme, pack_rgba, view_of,
};
use atlas_scene::floors::pack;
use atlas_scene::pick::{NodeId, PickKind, word};
use atlas_scene::{Caps, DiffBatch, LodParams, SceneDiff, SceneSnapshot, select};
use glam::{DVec2, DVec3};

const W: u32 = 128;
const H: u32 = 96;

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

/// One loop turn of a 60 Hz loop. An offscreen frame never waits for the
/// GPU and takes a millisecond of CPU, so a test that drew frames back to
/// back would ask a slow adapter (WARP, a paravirtual Metal device) for its
/// answer long before a real frame had passed.
fn frame_pause() {
    std::thread::sleep(std::time::Duration::from_millis(16));
}

/// Most frames a test waits for a pick before failing.
const MAX_FRAMES: u32 = 200;

/// Paced frames (ms) a pick may take on adapters other than lavapipe:
/// CI's WARP (Windows) and paravirtual Metal (macOS) runners. A latency
/// bound for them, not the acceptance figure: 3 frames on real Metal and
/// D3D12 hardware is checked on Jon's Mac, not here.
///
/// Measured in CI on commit de2153c (42 picks each): Microsoft Basic Render
/// Driver (WARP, D3D12) worst 3 frames (48 ms; 38 picks in 1 frame, 1 in 2,
/// 3 in 3), Apple Paravirtual device (Metal) worst 2 frames (32 ms; 34 in
/// 1, 8 in 2), lavapipe 1 frame. The bound is ten times the worst.
const OTHER_ADAPTER_BOUND_MS: u32 = 480;

/// Checks a pick's latency: within 3 frames on lavapipe (the acceptance
/// criterion), within [`OTHER_ADAPTER_BOUND_MS`] of 16 ms frames on any
/// other adapter. Every measurement is written to the test log (straight to
/// stderr, which the test harness does not capture), so CI shows it.
fn check_frames(adapter: &str, frames: u32) {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "PICK-LATENCY adapter={adapter:?} frames={frames} paced_ms={}",
        frames * 16
    );
    if adapter.contains("llvmpipe") {
        assert!(frames <= 3, "a pick took {frames} frames on {adapter}");
    } else {
        assert!(
            frames * 16 <= OTHER_ADAPTER_BOUND_MS,
            "a pick took {frames} paced frames on {adapter}"
        );
    }
}

fn px_of(p: DVec2) -> (u32, u32) {
    (p.x.floor() as u32, p.y.floor() as u32)
}

/// Draws frames and polls until `token` comes back; the number of frames
/// it took. Never waits for the GPU.
fn await_pick(
    renderer: &mut Renderer,
    camera: &MapCamera,
    batches: &[BuildingBatch],
    token: u64,
) -> (RawPick, u32) {
    for frame in 1..=MAX_FRAMES {
        renderer.render(camera, batches);
        frame_pause();
        if let Some((_, p)) = renderer.take_picks().into_iter().find(|(t, _)| *t == token) {
            check_frames(&renderer.adapter_info().name, frame);
            return (p, frame);
        }
    }
    panic!("pick {token} not delivered within {MAX_FRAMES} frames");
}

struct Three {
    camera: MapCamera,
    batches: Vec<BuildingBatch>,
    /// Roof centres, world.
    roofs: [DVec3; 3],
    words: [u32; 3],
    ground: DVec3,
}

/// Three coloured towers side by side, seen from above, far from the
/// world origin.
fn three(renderer: &mut Renderer) -> Three {
    const FAR: f64 = 1_000_000.0;
    let colours = [
        pack_rgba(230, 20, 20, 255),
        pack_rgba(20, 230, 20, 255),
        pack_rgba(20, 20, 230, 255),
    ];
    let words = [
        word(PickKind::File, 7),
        word(PickKind::File, 8),
        word(PickKind::File, 9),
    ];
    let heights = [3.0, 4.0, 2.0];
    let instances: Vec<BuildingInstance> = (0..3)
        .map(|i| BuildingInstance {
            local_xy: [i as f32 * 8.0, 0.0],
            footprint: 4.0,
            height_a: heights[i],
            height_b: heights[i],
            color_a: colours[i],
            color_b: colours[i],
            flags: BuildingInstance::flags_for(Shape::Tower, 0),
            strip: 0,
            id: words[i],
        })
        .collect();
    let buffer = renderer.upload_instances(&instances);
    let origin = DVec3::new(FAR - 10.0, FAR, 0.0);
    let batches = vec![BuildingBatch {
        buffer,
        origin,
        instances: 0..3,
        shape: Shape::Tower,
        fade: Default::default(),
    }];
    let mut camera = MapCamera {
        target: DVec2::new(FAR + 0.0, FAR + 2.0),
        distance: 40.0,
        heading: 0.0,
        tilt: 0.0,
        ..MapCamera::default()
    };
    camera.set_viewport(W, H);
    let roofs = std::array::from_fn(|i| {
        origin + DVec3::new(i as f64 * 8.0 + 2.0, 2.0, f64::from(heights[i]))
    });
    Three {
        camera,
        batches,
        roofs,
        words,
        ground: DVec3::new(FAR, FAR + 12.0, 0.0),
    }
}

#[test]
fn picking_returns_each_building_and_ground_within_three_frames() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let s = three(&mut renderer);
    let mut worst = 0;
    for (i, roof) in s.roofs.iter().enumerate() {
        let px = px_of(s.camera.project(*roof).unwrap());
        renderer.request_pick(&s.camera, px, i as u64, PickMode::Click, &s.batches);
        let (got, frames) = await_pick(&mut renderer, &s.camera, &s.batches, i as u64);
        assert_eq!(got.word, s.words[i], "building {i} at {px:?}");
        assert_eq!(got.floor, None, "a roof has no floor");
        worst = worst.max(frames);
    }
    let px = px_of(s.camera.project(s.ground).unwrap());
    renderer.request_pick(&s.camera, px, 99, PickMode::Click, &s.batches);
    let (got, frames) = await_pick(&mut renderer, &s.camera, &s.batches, 99);
    assert_eq!(got, RawPick::default(), "ground picks nothing");
    worst = worst.max(frames);
    // Off the target: nothing, no GPU work.
    renderer.request_pick(&s.camera, (W, 0), 100, PickMode::Click, &s.batches);
    assert_eq!(renderer.take_picks(), vec![(100, RawPick::default())]);
    println!("picks delivered within {worst} frames");
    check_frames(&renderer.adapter_info().name, worst);
    assert!(!renderer.picks_pending());
    // The pick draws are counted in the frame after them.
    renderer.request_pick(&s.camera, (0, 0), 101, PickMode::Click, &s.batches);
    let stats = renderer.render(&s.camera, &s.batches);
    assert_eq!(stats.pick_draw_calls, 1);
    assert_eq!(
        stats.draw_calls,
        2 + stats.post_draw_calls + 1,
        "ground, batch, tone map, pick"
    );
    while renderer.picks_pending() {
        renderer.take_picks();
        renderer.render(&s.camera, &s.batches);
        frame_pause();
    }
}

#[test]
fn a_pixel_on_a_facade_returns_its_floor() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(256, 256) else {
        return;
    };
    const FOOTPRINT: f32 = 10.0;
    const HEIGHT: f32 = 20.0;
    const OFFSET: u32 = 4100;
    // Four bands of a quarter each, top first.
    let words: Vec<u32> = (1..=4)
        .map(|i| pack(if i == 4 { 65535 } else { i * 65535 / 4 }, 0))
        .collect();
    renderer.write_floors(OFFSET, &words);
    let strip = OFFSET << 8 | 4;
    let id = word(PickKind::File, 3);
    let buffer = renderer.upload_instances(&[BuildingInstance {
        local_xy: [0.0, 0.0],
        footprint: FOOTPRINT,
        height_a: HEIGHT,
        height_b: HEIGHT,
        color_a: pack_rgba(120, 130, 150, 255),
        color_b: pack_rgba(120, 130, 150, 255),
        flags: BuildingInstance::flags_for(Shape::Tower, 0),
        strip,
        id,
    }]);
    let batches = vec![BuildingBatch {
        buffer,
        origin: DVec3::ZERO,
        instances: 0..1,
        shape: Shape::Tower,
        fade: Default::default(),
    }];
    // Looking north at the south wall.
    let wall_x = f64::from(FOOTPRINT) / 2.0;
    let wall_y = 0.12 * f64::from(FOOTPRINT);
    let mut camera = MapCamera {
        target: DVec2::new(wall_x, 12.0),
        distance: 60.0,
        heading: 0.0,
        tilt: 70f64.to_radians(),
        ..MapCamera::default()
    };
    camera.set_viewport(256, 256);
    let at = |v: f64| {
        px_of(
            camera
                .project(DVec3::new(wall_x, wall_y, f64::from(HEIGHT) * (1.0 - v)))
                .unwrap(),
        )
    };
    renderer.set_floors_factor(1.0);
    for (token, v, band) in [(1, 0.125, 0), (2, 0.375, 1), (3, 0.625, 2), (4, 0.875, 3)] {
        renderer.request_pick(&camera, at(v), token, PickMode::Click, &batches);
        let (got, _) = await_pick(&mut renderer, &camera, &batches, token);
        assert_eq!(got.word, id, "v {v}");
        assert_eq!(got.floor, Some(band), "v {v}");
    }
    // Floors not drawn: no floor reported.
    renderer.set_floors_factor(0.0);
    renderer.request_pick(&camera, at(0.375), 5, PickMode::Click, &batches);
    let (got, _) = await_pick(&mut renderer, &camera, &batches, 5);
    assert_eq!((got.word, got.floor), (id, None));

    // Selected with floors drawn, both themes: the facade takes the accent
    // and its floor lines stay.
    renderer.set_floors_factor(1.0);
    for theme in [Theme::night(), Theme::blueprint()] {
        renderer.set_theme(&theme);
        renderer.set_highlight(0, id);
        renderer.render(&camera, &batches);
        let lit = renderer.read_pixels().unwrap();
        let c = pixel(&lit, 256, at(0.375));
        println!("{:?}: selected facade with floors {c:?}", theme.id);
        assert!(
            chroma_distance(c, theme.accent) < 0.1,
            "{:?}: facade with floors takes the accent: {c:?}",
            theme.id
        );
        renderer.set_highlight(0, 0);
    }
}

#[test]
fn hovers_coalesce_and_clicks_are_never_dropped() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let s = three(&mut renderer);
    let px: Vec<(u32, u32)> = s
        .roofs
        .iter()
        .map(|r| px_of(s.camera.project(*r).unwrap()))
        .collect();
    // More requests than read-back slots, with no poll in between.
    let mut clicks = Vec::new();
    for k in 0..(PICK_SLOTS as u64 * 3) {
        let b = (k % 3) as usize;
        if k % 2 == 0 {
            clicks.push((k, s.words[b]));
            renderer.request_pick(&s.camera, px[b], k, PickMode::Click, &s.batches);
        } else {
            renderer.request_pick(&s.camera, px[b], k, PickMode::Hover, &s.batches);
        }
    }
    let last_hover = PICK_SLOTS as u64 * 3 - 1;
    let mut got = Vec::new();
    for _ in 0..MAX_FRAMES {
        renderer.render(&s.camera, &s.batches);
        frame_pause();
        got.extend(renderer.take_picks());
        if !renderer.picks_pending() {
            break;
        }
    }
    assert!(!renderer.picks_pending());
    let got_clicks: Vec<(u64, u32)> = got
        .iter()
        .filter(|(t, _)| t % 2 == 0)
        .map(|(t, p)| (*t, p.word))
        .collect();
    assert_eq!(
        got_clicks, clicks,
        "every click, in order, with its building"
    );
    let hovers: Vec<&(u64, RawPick)> = got.iter().filter(|(t, _)| t % 2 == 1).collect();
    assert!(
        hovers.iter().any(|(t, _)| *t == last_hover),
        "the newest hover is answered: {hovers:?}"
    );
    assert!(
        hovers.len() < PICK_SLOTS * 3 / 2,
        "older hovers coalesced: {hovers:?}"
    );
    let (_, p) = hovers.iter().find(|(t, _)| *t == last_hover).unwrap();
    assert_eq!(p.word, s.words[(last_hover % 3) as usize]);
}

/// Colour with the brightest channel scaled to 1: the hue and saturation,
/// whatever the shading did to the brightness.
fn chroma(c: [u8; 3]) -> [f64; 3] {
    let m = f64::from(*c.iter().max().unwrap()).max(1.0);
    c.map(|v| f64::from(v) / m)
}

fn chroma_distance(a: [u8; 3], b: [u8; 3]) -> f64 {
    chroma(a)
        .iter()
        .zip(chroma(b))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

fn pixel(pixels: &[u8], w: u32, p: (u32, u32)) -> [u8; 3] {
    let i = (p.1 as usize * w as usize + p.0 as usize) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

#[test]
fn hover_and_selection_draw_in_the_accent_colour() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    // Pixels away from the highlighted buildings must not change: without
    // Night's bloom (#114), which glows the accent onto the ground around a
    // highlighted roof by a level or so.
    renderer.set_quality(atlas_render::RenderQuality {
        bloom: atlas_render::Bloom::Off,
        ..renderer.requested_quality()
    });
    let s = three(&mut renderer);
    for theme in [Theme::night(), Theme::blueprint()] {
        renderer.set_theme(&theme);
        renderer.set_highlight(0, 0);
        renderer.render(&s.camera, &s.batches);
        let plain = renderer.read_pixels().unwrap();
        let roof = px_of(s.camera.project(s.roofs[0]).unwrap());
        let other = px_of(s.camera.project(s.roofs[1]).unwrap());

        renderer.set_highlight(s.words[1], s.words[0]);
        renderer.render(&s.camera, &s.batches);
        let lit = renderer.read_pixels().unwrap();
        let accent = theme.accent;
        let (before, sel) = (pixel(&plain, W, roof), pixel(&lit, W, roof));
        println!(
            "{:?}: selected roof {before:?} -> {sel:?}, accent {accent:?}",
            theme.id
        );
        // The theme shades the roof (Night glass darkens it, Blueprint
        // lifts it towards white): its hue is the accent's.
        let tolerance = match theme.id {
            atlas_render::ThemeId::Night => 0.06,
            atlas_render::ThemeId::Blueprint => 0.06,
        };
        assert!(
            chroma_distance(sel, accent) < tolerance,
            "selected roof takes the accent: {before:?} -> {sel:?}"
        );
        assert!(chroma_distance(before, accent) > 0.6, "{before:?}");
        assert!(sel[0] > sel[1] && sel[1] > sel[2], "accent hue: {sel:?}");
        let (before, hov) = (pixel(&plain, W, other), pixel(&lit, W, other));
        assert!(
            chroma_distance(hov, accent) < chroma_distance(before, accent),
            "hovered roof moves towards the accent: {before:?} -> {hov:?}"
        );
        // The third building and the ground are untouched.
        let third = px_of(s.camera.project(s.roofs[2]).unwrap());
        assert_eq!(pixel(&plain, W, third), pixel(&lit, W, third));
        let ground = px_of(s.camera.project(s.ground).unwrap());
        assert_eq!(pixel(&plain, W, ground), pixel(&lit, W, ground));
    }
}

/// Tags every file of each snapshot in `batches` with node `base + file`.
fn with_nodes(batches: &mut [DiffBatch], base: u64) {
    for b in batches {
        for d in &mut b.diffs {
            if let SceneDiff::Snapshot(s) = d {
                let mut data = (*s.data).clone();
                Arc::make_mut(&mut data.pick_nodes).files = (0..data.building_count() as u64)
                    .map(|i| NodeId(base + i))
                    .collect();
                *d = SceneDiff::Snapshot(SceneSnapshot {
                    version: s.version,
                    data: Arc::new(data),
                });
            }
        }
    }
}

fn map_camera(extent: (u32, u32), distance: f64, w: u32, h: u32) -> MapCamera {
    let (ew, eh) = (f64::from(extent.0), f64::from(extent.1));
    let mut camera = MapCamera {
        target: DVec2::new(ew * 0.5, -eh * 0.5),
        distance,
        heading: 0.3,
        tilt: 0.0,
        ..MapCamera::default()
    };
    camera.set_viewport(w, h);
    camera
}

/// The tower the map drew whose roof centre is nearest the middle of the
/// screen: its pixel and pick word.
fn tower_near_centre(map: &MapRenderer, camera: &MapCamera) -> ((u32, u32), u32) {
    tower_near(map, camera, camera.viewport * 0.5)
}

/// The tower the map drew whose roof centre is nearest screen point `mid`.
fn tower_near(map: &MapRenderer, camera: &MapCamera, mid: DVec2) -> ((u32, u32), u32) {
    let mut best: Option<(f64, (u32, u32), u32)> = None;
    // Every chunk's tower array, and the batches drawn from it.
    let towers: Vec<_> = map
        .arrays()
        .filter(|a| a.kind == atlas_scene::ArrayKind::Buildings(Shape::Tower))
        .collect();
    for array in towers {
        let bytes = map.array_bytes(array);
        let buffer = map.array_buffer(array);
        let f = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        for b in map.batches().iter().filter(|b| Some(b.buffer) == buffer) {
            for i in b.instances.clone() {
                let r = i as usize * 40;
                let side = f64::from(f(r + 8));
                let centre = b.origin
                    + DVec3::new(
                        f64::from(f(r)) + side * 0.5,
                        f64::from(f(r + 4)) + side * 0.5,
                        f64::from(f(r + 12)),
                    );
                let Some(p) = camera.project(centre) else {
                    continue;
                };
                // Off the surface: not what a pixel can pick.
                if !(0.0..camera.viewport.x).contains(&p.x)
                    || !(0.0..camera.viewport.y).contains(&p.y)
                {
                    continue;
                }
                let d = p.distance(mid);
                let id = u32::from_le_bytes(bytes[r + 36..r + 40].try_into().unwrap());
                if best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, px_of(p), id));
                }
            }
        }
    }
    let (_, px, id) = best.expect("a tower on screen");
    (px, id)
}

/// Polls `map` (drawing frames) until `token` comes back.
fn await_map(map: &mut MapRenderer, camera: &MapCamera, token: u64) -> (PickResult, u32) {
    for frame in 1..=MAX_FRAMES {
        if let Some((_, r)) = map.picked().into_iter().find(|(t, _)| *t == token) {
            check_frames(&map.renderer().adapter_info().name, frame - 1);
            return (r, frame - 1);
        }
        map.frame(camera, 0.0);
        frame_pause();
    }
    panic!("pick {token} not delivered within {MAX_FRAMES} frames");
}

#[test]
fn map_picks_resolve_through_the_snapshot_they_were_drawn_with() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let mut first = synthetic_scene(3_000, 11);
    with_nodes(&mut first.batches, 1_000_000);
    let mut map = MapRenderer::new(renderer);
    // Before any scene: the ground.
    map.pick((1, 1), PickMode::Click, 1);
    assert_eq!(map.picked(), vec![(1, PickResult::Ground)]);
    for b in &first.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(first.extent, 15.0, W, H);
    map.prepare(&camera);
    let (centre, id) = tower_near_centre(&map, &camera);
    // Asked before a frame of this version: drawn after the next one.
    map.pick(centre, PickMode::Click, 2);
    assert!(map.picks_pending());
    let frame = map.draw(&camera, 0.0);
    assert!(frame.render.instances > 0);
    let (got, _) = await_map(&mut map, &camera, 2);
    let PickResult::File { file, node, .. } = got else {
        panic!("a tower's roof picks its file: {got:?}");
    };
    assert_eq!(word(PickKind::File, file), id);
    assert_eq!(node, Some(NodeId(1_000_000 + u64::from(file))));

    // Pick, then replace the scene before the result is taken: it still
    // names the old snapshot's node.
    map.pick(centre, PickMode::Click, 3);
    let mut second = synthetic_scene(2_000, 12);
    with_nodes(&mut second.batches, 5_000_000);
    let base = map.version();
    for b in &second.batches {
        let mut b = b.clone();
        b.version += base;
        if let Some(SceneDiff::Snapshot(s)) = b.diffs.iter_mut().find_map(|d| match d {
            SceneDiff::Snapshot(_) => Some(d),
            _ => None,
        }) {
            s.version += base;
        }
        map.apply(&b, 0.0).unwrap();
    }
    let mut got = None;
    for _ in 0..MAX_FRAMES {
        if let Some((_, r)) = map.picked().into_iter().find(|(t, _)| *t == 3) {
            got = Some(r);
            break;
        }
        // No frame: the pick needs none. A loop turn passes.
        frame_pause();
    }
    let got = got.expect("pick delivered without a frame");
    assert_eq!(
        got,
        PickResult::File {
            file,
            node: Some(NodeId(1_000_000 + u64::from(file))),
            floor: None
        },
        "resolved through the old snapshot"
    );
    assert!(!map.picks_pending());
}

#[test]
fn a_pick_waiting_for_a_new_version_asks_for_a_frame() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(built.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let (px, id) = tower_near_centre(&map, &camera);
    // The idle loop: nothing moves, no frame wanted.
    assert!(!map.needs_frame(0.0, false));
    // A new scene version arrives (here a floors-only batch) and a click
    // comes before its frame: the pick waits for that frame, and the idle
    // loop is told to draw it.
    let next = DiffBatch {
        version: map.version() + 1,
        diffs: vec![SceneDiff::Floors {
            offset: 1,
            words: vec![pack(65535, 0)].into(),
        }],
    };
    map.apply(&next, 0.0).unwrap();
    map.pick(px, PickMode::Click, 5);
    assert!(map.picks_pending());
    assert!(map.picked().is_empty(), "nothing before the frame");
    assert!(
        map.needs_frame(0.0, false),
        "a waiting pick asks for a frame"
    );
    // The loop draws only when asked, then polls.
    let mut got = None;
    for _ in 0..MAX_FRAMES {
        if map.needs_frame(0.0, false) {
            map.frame(&camera, 0.0);
        }
        // A loop turn: the GPU works meanwhile, nothing here waits for it.
        frame_pause();
        if let Some((_, r)) = map.picked().into_iter().find(|(t, _)| *t == 5) {
            got = Some(r);
            break;
        }
    }
    let got = got.expect("answered");
    assert_eq!(got.word(), id);
    assert!(!map.needs_frame(0.0, false));
    assert!(!map.picks_pending());
}

#[test]
fn picking_works_on_the_2d_map() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    map.animations_mut().set_flat(1.0);
    for heading in [0.0, 0.3] {
        let mut camera = map_camera(built.extent, 15.0, W, H);
        camera.heading = heading;
        camera.projection = atlas_render::Projection::TopDown;
        map.frame(&camera, 0.0);
        assert_eq!(map.renderer().flat(), 1.0);
        let (px, id) = tower_near_centre(&map, &camera);
        map.pick(px, PickMode::Click, 1);
        let (got, frames) = await_map(&mut map, &camera, 1);
        assert_eq!(got.word(), id, "heading {heading}: {got:?}");
        check_frames(&map.renderer().adapter_info().name, frames);
        // Hover and selection draw in the accent in 2D too.
        map.set_selection(Some(got));
        map.frame(&camera, 0.0);
        let lit = map.renderer().read_pixels().unwrap();
        let c = pixel(&lit, W, px);
        assert!(
            chroma_distance(c, Theme::night().accent) < 0.06,
            "2D selection takes the accent: {c:?}"
        );
        map.set_selection(None);
    }
}

#[test]
fn map_selection_highlights_the_picked_building() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(built.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let plain = map.renderer().read_pixels().unwrap();
    let (centre, id) = tower_near_centre(&map, &camera);
    map.pick(centre, PickMode::Hover, 7);
    let (got, frames) = await_map(&mut map, &camera, 7);
    assert_eq!(got.word(), id, "{got:?}");
    check_frames(&map.renderer().adapter_info().name, frames);
    map.set_selection(Some(got));
    map.frame(&camera, 0.0);
    let lit = map.renderer().read_pixels().unwrap();
    let accent = Theme::night().accent;
    let (a, b) = (pixel(&plain, W, centre), pixel(&lit, W, centre));
    assert!(
        chroma_distance(b, accent) < 0.06,
        "selected building takes the accent: {a:?} -> {b:?}"
    );
    // Clearing restores the plain image.
    map.set_selection(Some(PickResult::Ground));
    map.frame(&camera, 0.0);
    assert_eq!(map.renderer().read_pixels().unwrap(), plain);
    // A block of the scene at a far zoom picks its module or district.
    let far = map_camera(built.extent, 4_000.0, W, H);
    map.frame(&far, 0.0);
    map.pick((W / 2, H / 2), PickMode::Click, 8);
    let (got, _) = await_map(&mut map, &far, 8);
    println!("far pick: {got:?}");
    assert!(!matches!(got, PickResult::File { .. }), "{got:?}");
}

/// The docked layout (#131): the camera covers the whole surface and is
/// shifted so the map rectangle's centre is the target (as atlas-app's
/// `frame_in_rect` does). A pick takes window-relative physical pixels:
/// the pixel a building is drawn at in the surface picks it.
#[test]
fn a_docked_pick_takes_window_relative_pixels() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let mut camera = map_camera(built.extent, 20.0, W, H);
    // The map rectangle: the right part of the surface, panels on the left.
    let rect_x = f64::from(W) * 0.3;
    let rect_centre = DVec2::new((rect_x + f64::from(W)) * 0.5, f64::from(H) * 0.5);
    camera.pan_screen(camera.viewport * 0.5, rect_centre);
    map.frame(&camera, 0.0);
    let (px, id) = tower_near(&map, &camera, rect_centre);
    assert!(
        f64::from(px.0) > rect_x && px.0 < W && px.1 < H,
        "inside the map rectangle: {px:?}"
    );
    map.pick(px, PickMode::Click, 9);
    let (got, _) = await_map(&mut map, &camera, 9);
    assert_eq!(got.word(), id, "{got:?}");
}

/// A hover asked every loop turn, as when the pointer moves each frame
/// (#276): answers keep coming. Before the fix each new hover dropped the
/// one in flight, so almost none was ever answered. On lavapipe (an answer
/// within a frame) at least half are answered; on the slower CI adapters
/// (WARP, paravirtual Metal, up to three frames) at least one in four.
/// Answers arrive in request order, all name the tower under the pixel,
/// and nothing is left pending once the pointer stops.
#[test]
fn a_hover_every_frame_is_answered_at_a_steady_rate() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(built.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let (px, id) = tower_near_centre(&map, &camera);
    const TURNS: u64 = 120;
    let mut got: Vec<(u64, PickResult)> = Vec::new();
    let mut drawn = 0;
    for t in 1..=TURNS {
        drawn += map.frame(&camera, 0.0).render.picks;
        map.pick(px, PickMode::Hover, t);
        got.extend(map.picked());
        frame_pause();
    }
    let in_loop = got.len() as u64;
    for _ in 0..MAX_FRAMES {
        if !map.picks_pending() {
            break;
        }
        got.extend(map.picked());
        frame_pause();
    }
    assert!(
        !map.picks_pending(),
        "picks left pending after the pointer stopped"
    );
    let adapter = map.renderer().adapter_info().name.clone();
    println!("{adapter}: {in_loop} of {TURNS} hovers answered in the loop, {drawn} drawn");
    let share = if adapter.contains("llvmpipe") { 2 } else { 4 };
    assert!(
        in_loop * share >= TURNS,
        "{in_loop} of {TURNS} hovers answered on {adapter}, want at least 1 in {share}"
    );
    assert!(
        got.windows(2).all(|w| w[0].0 < w[1].0),
        "answers out of request order: {got:?}"
    );
    assert_eq!(
        got.last().map(|g| g.0),
        Some(TURNS),
        "the last hover is answered"
    );
    for (t, r) in &got {
        assert_eq!(r.word(), id, "hover {t}");
    }
}

/// A hover answered at once (off the map) supersedes an older hover still
/// in flight (#276 review): the older answer is never delivered after it,
/// and nothing stays pending.
#[test]
fn a_hover_off_the_map_supersedes_one_in_flight() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(built.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let (px, _) = tower_near_centre(&map, &camera);
    map.pick(px, PickMode::Hover, 1);
    map.pick((W + 5, H / 2), PickMode::Hover, 2);
    let mut got = Vec::new();
    for _ in 0..MAX_FRAMES {
        got.extend(map.picked());
        if !map.picks_pending() {
            break;
        }
        frame_pause();
    }
    assert!(!map.picks_pending(), "a superseded hover stayed pending");
    assert_eq!(got, vec![(2, PickResult::Ground)]);
}

/// The draws a pick takes on the 1,000,000-building city, over a sweep of
/// views and pixels: at most `PICK_MAX_DRAWS`, and how many the ray would
/// need without the cap. Release build recommended.
#[test]
#[ignore = "builds the 1,000,000-building city; run with --ignored"]
fn pick_draws_on_the_million_building_city() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(2560, 1440) else {
        return;
    };
    let built = synthetic_scene(1_000_000, atlas_layout::SyntheticParams::default().seed);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let data = map.snapshot().expect("a snapshot").data.clone();
    // The node tables at this size (the synthetic city has no node ids,
    // so counted from what a real city fills them with: one per item).
    let items = data.building_count()
        + built.source.city.modules.len()
        + built.source.city.districts.len()
        + built.source.city.regions.len();
    println!(
        "node tables: {items} ids, {:.1} MB ({} files, {} modules, {} districts, {} regions)",
        (items * size_of::<NodeId>()) as f64 / 1e6,
        data.building_count(),
        built.source.city.modules.len(),
        built.source.city.districts.len(),
        built.source.city.regions.len()
    );
    let mut max_capped = 0;
    let mut max_needed = 0;
    let mut picks = 0;
    let caps = Caps {
        draw_calls: Caps::default().draw_calls - PICK_MAX_DRAWS,
        ..Caps::default()
    };
    for distance in [20_000.0, 5_000.0, 1_000.0, 200.0, 40.0] {
        let camera = map_camera(built.extent, distance, 2560, 1440);
        let sel = select(&data, &view_of(&camera), caps, &LodParams::default(), None);
        for py in (0..1440).step_by(180) {
            for px in (0..2560).step_by(320) {
                let (eye, dir) =
                    camera.screen_ray_from(DVec2::new(f64::from(px) + 0.5, f64::from(py) + 0.5));
                let h = |k, c, i| atlas_render::scene_height(&data, k, c, i);
                let needed =
                    atlas_render::pick_batches(&data, &sel, eye, dir, &h, usize::MAX).len();
                let capped =
                    atlas_render::pick_batches(&data, &sel, eye, dir, &h, PICK_MAX_DRAWS as usize)
                        .len();
                max_needed = max_needed.max(needed);
                max_capped = max_capped.max(capped);
                picks += 1;
            }
        }
        // Through the map on the GPU: the draws show in the next frame.
        map.frame(&camera, 0.0);
        map.pick((1280, 720), PickMode::Click, 1);
        let frame = map.frame(&camera, 0.0);
        assert!(frame.render.pick_draw_calls <= PICK_MAX_DRAWS);
        assert!(frame.render.draw_calls <= Caps::default().draw_calls);
        println!(
            "distance {distance}: centre pick {} draws, frame {} draws",
            frame.render.pick_draw_calls, frame.render.draw_calls
        );
        while map.picks_pending() {
            map.picked();
            map.frame(&camera, 0.0);
            frame_pause();
        }
    }
    println!(
        "{picks} picks: at most {max_capped} draws (cap {PICK_MAX_DRAWS}); uncapped the ray would need {max_needed}"
    );
    assert!(max_capped <= PICK_MAX_DRAWS as usize);
}

#[test]
fn the_pick_path_never_waits_for_the_gpu() {
    // Review aid for "no blocking call on the pick path": neither pick
    // module names a waiting poll.
    for src in [
        include_str!("../src/renderer/passes/pick.rs"),
        include_str!("../src/map/pick.rs"),
    ] {
        assert!(!src.contains("PollType::Wait"));
        assert!(!src.contains("wait_indefinitely"));
        assert!(!src.contains("finish_frame"));
        assert!(!src.contains("read_pixels("));
    }
}

/// Review findings on #218: picks off the map, picks queued across a new
/// scene version, the highlight across a new snapshot and a clear, and the
/// pick draws a frame reports.
#[test]
fn picks_survive_new_versions_and_stay_in_budget() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let mut built = synthetic_scene(3_000, 11);
    with_nodes(&mut built.batches, 1_000);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let camera = map_camera(built.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let (px, id) = tower_near_centre(&map, &camera);

    // Off the map rectangle: the ground, not whatever plate the ray meets.
    map.pick((W + 5, H / 2), PickMode::Click, 1);
    assert_eq!(map.picked(), vec![(1, PickResult::Ground)]);

    // More clicks than read-back slots, then a new version before any poll:
    // the queued ones go back to wait for its frame, every click is
    // answered with the tower.
    let n = PICK_SLOTS as u64 * 2;
    for t in 10..10 + n {
        map.pick(px, PickMode::Click, t);
    }
    let next = DiffBatch {
        version: map.version() + 1,
        diffs: vec![SceneDiff::Floors {
            offset: 1,
            words: vec![pack(65535, 0)].into(),
        }],
    };
    map.apply(&next, 0.0).unwrap();
    assert!(
        map.needs_frame(0.0, false),
        "the re-queued picks want a frame"
    );
    let mut got = Vec::new();
    let mut most_pick_draws = 0;
    for _ in 0..MAX_FRAMES {
        if map.needs_frame(0.0, false) {
            let f = map.frame(&camera, 0.0);
            most_pick_draws = most_pick_draws.max(f.render.pick_draw_calls);
            assert!(f.render.pick_draw_calls <= PICK_MAX_DRAWS);
            assert!(f.render.draw_calls <= Caps::default().draw_calls);
        }
        got.extend(map.picked());
        if !map.picks_pending() {
            break;
        }
        frame_pause();
    }
    got.sort_by_key(|g| g.0);
    assert_eq!(got.len(), n as usize, "{got:?}");
    for (t, r) in &got {
        assert_eq!(r.word(), id, "click {t}");
    }

    // Many picks between two frames: the frame reports one pick's draws.
    for t in 100..110 {
        map.pick(px, PickMode::Click, t);
        frame_pause();
        map.picked();
    }
    let f = map.frame(&camera, 0.0);
    assert!(f.render.picks >= 1, "{:?}", f.render);
    assert!(f.render.pick_draw_calls <= PICK_MAX_DRAWS);
    while map.picks_pending() {
        map.picked();
        frame_pause();
    }

    // The highlight follows its node into a snapshot that numbers files
    // differently, and a clear drops it.
    let picked = PickResult::resolve(&map.snapshot().unwrap().data, id, None);
    map.set_selection(Some(picked));
    assert_eq!(map.renderer().highlight(), (0, id));
    let PickResult::File {
        file,
        node: Some(node),
        ..
    } = picked
    else {
        panic!("{picked:?}");
    };
    let mut data = (*map.snapshot().unwrap().data).clone();
    let count = data.pick_nodes.files.len();
    let nodes = Arc::make_mut(&mut data.pick_nodes);
    // Shift every file's node one place: the selected node now sits at
    // the next index.
    nodes.files.rotate_right(1);
    let moved = (file as usize + 1) % count;
    assert_eq!(nodes.files[moved], node);
    let version = map.version() + 1;
    map.apply(
        &DiffBatch {
            version,
            diffs: vec![SceneDiff::Snapshot(SceneSnapshot {
                version,
                data: Arc::new(data),
            })],
        },
        0.0,
    )
    .unwrap();
    assert_eq!(
        map.renderer().highlight(),
        (0, word(PickKind::File, moved as u32))
    );
    map.clear();
    assert_eq!(map.renderer().highlight(), (0, 0));
}

/// #234: building ids survive removals and additions, so a pick at the
/// same pixel names the same file's node before and after, and the
/// selection highlight keeps its word without a remap.
#[test]
fn picks_and_the_highlight_survive_removed_and_added_files() {
    use atlas_render::synthetic::synthetic_source;
    use atlas_scene::{SceneMsg, SceneSource, SceneStage, SceneWorker, WorkerConfig};
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let (src, _) = synthetic_source(3_000, 11);
    let mut city = (*src.city).clone();
    city.building_nodes = (0..city.buildings.len() as u64)
        .map(|i| NodeId(7_000 + i))
        .collect();
    let src = SceneSource {
        city: Arc::new(city),
        ..src
    };
    let mut worker = SceneWorker::new(WorkerConfig {
        leaf_cells: 64,
        ..WorkerConfig::default()
    });
    let mut map = MapRenderer::new(renderer);
    for b in worker.handle(
        SceneMsg::Build {
            input_version: 1,
            source: src.clone(),
            lens: None,
            upto: SceneStage::Measured,
        },
        0,
    ) {
        map.apply(&b, 0.0).unwrap();
    }
    let camera = map_camera(src.city.extent, 15.0, W, H);
    map.frame(&camera, 0.0);
    let (px, id) = tower_near_centre(&map, &camera);
    map.pick(px, PickMode::Click, 1);
    let (before, _) = await_map(&mut map, &camera, 1);
    let PickResult::File {
        file,
        node: Some(node),
        ..
    } = before
    else {
        panic!("a tower picks its file: {before:?}");
    };
    assert_eq!(word(PickKind::File, file), id);
    let index = map.snapshot().unwrap().data.file_of(file).unwrap() as usize;
    assert_eq!(node, src.city.building_nodes[index]);
    map.set_selection(Some(before));
    assert_eq!(map.renderer().highlight(), (0, id));

    // Remove the first file (every later index shifts down), then add one
    // at the front (every index shifts up): the tower keeps its word.
    let mut removed = (*src.city).clone();
    let mut files = src.files.to_vec();
    removed.buildings.remove(0);
    removed.building_nodes.remove(0);
    files.remove(0);
    let gone = SceneSource {
        city: Arc::new(removed.clone()),
        files: files.clone().into(),
        unit_count: src.unit_count,
    };
    let mut back = removed;
    back.buildings.insert(0, src.city.buildings[0]);
    // Below every other node of the first module: the order holds.
    back.building_nodes.insert(0, NodeId(6_999));
    files.insert(0, src.files[0]);
    let back = SceneSource {
        city: Arc::new(back),
        files: files.into(),
        unit_count: src.unit_count,
    };
    for (v, next) in [(2u64, gone), (3, back)] {
        for b in worker.handle(
            SceneMsg::Update {
                input_version: v,
                source: next.clone(),
                changed: Vec::new(),
                report: None,
                lens: None,
            },
            v * 1_000,
        ) {
            map.apply(&b, 0.0).unwrap();
        }
        assert_eq!(map.renderer().highlight(), (0, id), "version {v}");
        map.frame(&camera, 0.0);
        map.pick(px, PickMode::Click, v);
        let (got, _) = await_map(&mut map, &camera, v);
        assert_eq!(got, before, "version {v}");
        let data = &map.snapshot().unwrap().data;
        let index = data.file_of(file).unwrap() as usize;
        assert_eq!(next.city.building_nodes[index], node, "version {v}");
        assert_ne!(index, 0, "the picked tower is not the file that moved");
    }
}

#[test]
fn during_a_cross_fade_a_pick_takes_the_incoming_form() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let built = synthetic_scene(3_000, 11);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    // Far (blocks), then near at once: tiles fade from blocks to buildings.
    let far = map_camera(built.extent, 120.0, W, H);
    let near = map_camera(built.extent, 15.0, W, H);
    map.frame(&far, 0.0);
    let mut now = 1_000.0;
    let mut frame = map.frame(&near, now);
    for _ in 0..5 {
        if frame.selection.fades > 0 {
            break;
        }
        now += 10.0;
        frame = map.frame(&near, now);
    }
    assert!(
        frame.selection.fades > 0,
        "no fade started: {:?}",
        frame.selection
    );
    let (px, id) = tower_near_centre(&map, &near);
    map.pick(px, PickMode::Click, 1);
    let mut got = None;
    for _ in 0..MAX_FRAMES {
        now += 2.0;
        let f = map.frame(&near, now);
        assert!(
            f.render.draw_calls <= Caps::default().draw_calls,
            "{:?}",
            f.render
        );
        if let Some((_, r)) = map.picked().into_iter().find(|(t, _)| *t == 1) {
            got = Some((r, f.selection.fades));
            break;
        }
        frame_pause();
    }
    let (got, fades) = got.expect("answered");
    println!("picked {got:?} with {fades} fades running");
    assert_eq!(
        got.word(),
        id,
        "the incoming building, not the outgoing block"
    );
}

#[test]
fn picking_works_at_high_and_low_quality_and_after_a_resize() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip(W, H) else {
        return;
    };
    let s = three(&mut renderer);
    for quality in [
        atlas_render::RenderQuality::HIGH,
        atlas_render::RenderQuality::LOW,
    ] {
        let got_quality = renderer.set_quality(quality);
        println!("asked {quality:?}, got {got_quality:?}");
        assert_eq!(got_quality, quality, "lavapipe offers both");
        for size in [(W, H), (W * 2, H * 2)] {
            renderer.resize(PhysicalSize::new(size.0, size.1));
            let mut camera = s.camera;
            camera.set_viewport(size.0, size.1);
            let stats = renderer.render(&camera, &s.batches);
            assert_eq!(stats.skipped, None);
            for (i, roof) in s.roofs.iter().enumerate() {
                let px = px_of(camera.project(*roof).unwrap());
                let token = 1_000 + i as u64;
                renderer.request_pick(&camera, px, token, PickMode::Click, &s.batches);
                let (got, frames) = await_pick(&mut renderer, &camera, &s.batches, token);
                assert_eq!(got.word, s.words[i], "{quality:?} {size:?} building {i}");
                check_frames(&renderer.adapter_info().name, frames);
            }
            // Pick, post and scene draws together stay within the 200.
            renderer.request_pick(&camera, (0, 0), 9, PickMode::Click, &s.batches);
            let stats = renderer.render(&camera, &s.batches);
            assert!(stats.draw_calls <= 200);
            assert_eq!(
                stats.draw_calls,
                1 + 1 + stats.post_draw_calls + stats.pick_draw_calls,
                "ground, batch, post, pick: {stats:?}"
            );
            while renderer.picks_pending() {
                renderer.take_picks();
                renderer.render(&camera, &s.batches);
                frame_pause();
            }
        }
    }
}
