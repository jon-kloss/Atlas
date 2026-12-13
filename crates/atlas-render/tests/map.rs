//! `MapRenderer` (#106) on a real adapter:
//!
//! - frames drawn through it are pixel-identical to the M0 path (the scene
//!   data uploaded directly, selection by hand) for the same cameras;
//! - scene batches applied between frames, while flying, never leave a
//!   frame whose buffers disagree with the snapshot selection reads;
//! - a refused batch changes nothing.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. A software
//! adapter (Mesa lavapipe) is enough; nothing is timed.

mod common;

use std::sync::Arc;

use std::collections::BTreeMap;

use atlas_render::synthetic::{LEAF_CELLS, synthetic_scene, synthetic_source};
use atlas_render::{
    BlockInstance, BlockRole, BuildingBatch, BuildingInstance, MapCamera, MapRenderer,
    PhysicalSize, RenderError, RenderQuality, RenderTarget, Renderer, RendererOptions, Shape,
    view_of,
};
use atlas_scene::{
    ApplyError, ArrayId, ArrayKind, BatchKind, BlockRecord, Caps, DiffBatch, LensColour, LensId,
    LensInput, LodParams, SceneData, SceneDiff, SceneInput, SceneModel, SceneMsg, Selection,
    TOP_CHUNK, ZoomLevel, select,
};
use glam::{DVec2, DVec3};

const W: u32 = 320;
const H: u32 = 180;
const SEED: u64 = 0x5EED;

fn renderer_or_skip() -> Option<Renderer> {
    renderer_with(RendererOptions::default())
}

/// The lowest render quality: for tests that read the zoom level or the
/// plan and never the pixels, and that draw many frames. Much cheaper per
/// frame on a software adapter (#320); the other zoom tests keep the default
/// quality so that path stays covered.
fn renderer_low_or_skip() -> Option<Renderer> {
    renderer_with(RendererOptions {
        quality: RenderQuality::LOW,
        ..RendererOptions::default()
    })
}

fn renderer_with(options: RendererOptions) -> Option<Renderer> {
    match Renderer::new_blocking(RenderTarget::Offscreen, PhysicalSize::new(W, H), options) {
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

fn camera(target: DVec2, distance: f64, heading: f64, tilt: f64) -> MapCamera {
    let mut c = MapCamera {
        target,
        distance,
        heading,
        tilt,
        ..MapCamera::default()
    };
    c.set_viewport(W, H);
    c
}

/// Whole city, a district from above at an angle, street level.
fn three_cameras(extent: (u32, u32)) -> [MapCamera; 3] {
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    let mut whole = camera(centre, 1.0, 0.0, 0.5);
    whole.fit(DVec2::new(0.0, -h), DVec2::new(w, 0.0));
    [
        whole,
        camera(centre + DVec2::new(w * 0.1, h * 0.05), w * 0.25, 0.7, 0.9),
        camera(centre - DVec2::new(w * 0.15, 0.0), 40.0, 2.1, 1.15),
    ]
}

/// The M0 path, as the viewer's former glue did it: the scene data built
/// directly and uploaded record by record, one buffer per array.
struct M0 {
    scene: SceneData,
    buffers: BTreeMap<ArrayId, atlas_render::BufferId>,
}

fn blocks(records: &[BlockRecord]) -> Vec<BlockInstance> {
    records
        .iter()
        .map(|b| BlockInstance {
            local_xy: b.local_xy,
            size: b.size,
            height_a: b.height,
            height_b: b.height,
            color_a: b.color,
            color_b: b.color,
            id: b.pick,
        })
        .collect()
}

/// The block records of a block or plate array of `scene`.
fn block_records(scene: &SceneData, a: ArrayId) -> Vec<BlockRecord> {
    let kind = match a.kind {
        ArrayKind::ModuleBlocks => 0,
        ArrayKind::DistrictBlocks => 1,
        ArrayKind::RegionBlocks => 2,
        ArrayKind::DistrictPlates => return scene.district_plates.clone(),
        ArrayKind::ModulePlates => return scene.module_plates.clone(),
        ArrayKind::RegionPlates => return scene.region_plates.clone(),
        ArrayKind::Buildings(_) => return Vec::new(),
    };
    if a.chunk == TOP_CHUNK {
        return scene.top.records(kind).to_vec();
    }
    let c = &scene.chunks[scene.chunk_index(a.chunk).unwrap()];
    [&c.module_blocks, &c.district_blocks, &c.region_blocks][kind].clone()
}

impl M0 {
    fn upload(renderer: &mut Renderer, scene: SceneData) -> M0 {
        let mut buffers = BTreeMap::new();
        for a in ArrayId::all(&scene) {
            let id = match a.kind {
                ArrayKind::Buildings(shape) => {
                    let c = scene.chunk_index(a.chunk).unwrap() as u32;
                    let instances: Vec<BuildingInstance> = scene
                        .buildings(c, shape)
                        .iter()
                        .map(|b| BuildingInstance {
                            local_xy: b.local_xy,
                            footprint: b.footprint,
                            height_a: b.height,
                            height_b: b.height,
                            color_a: b.color,
                            color_b: b.color,
                            flags: BuildingInstance::flags_for(
                                Shape::from_u8(b.shape).unwrap(),
                                (b.flags & 0xFF) as u8,
                            ),
                            strip: 0,
                            id: atlas_scene::pick::word(atlas_scene::PickKind::File, b.id),
                        })
                        .collect();
                    renderer.upload_instances(&instances)
                }
                kind => {
                    let role = if kind.is_plate() {
                        BlockRole::Plate
                    } else {
                        BlockRole::Merged
                    };
                    renderer.upload_blocks(&blocks(&block_records(&scene, a)), role)
                }
            };
            buffers.insert(a, id);
        }
        M0 { scene, buffers }
    }

    fn batches(&self, sel: &Selection) -> Vec<BuildingBatch> {
        sel.plates
            .iter()
            .chain(&sel.batches)
            .map(|b| {
                let array = ArrayId::new(b.chunk, ArrayKind::from(b.kind));
                BuildingBatch {
                    buffer: self.buffers[&array],
                    origin: DVec3::from_array(b.origin),
                    instances: b.range.start..b.range.end,
                    shape: match b.kind {
                        BatchKind::Buildings(s) => s,
                        _ => Shape::Tower,
                    },
                    fade: b.fade,
                }
            })
            .collect()
    }
}

fn record_count(data: &SceneData, array: ArrayId) -> usize {
    match array.kind {
        ArrayKind::Buildings(s) => data
            .chunk_index(array.chunk)
            .map_or(0, |c| data.buildings(c as u32, s).len()),
        _ => block_records(data, array).len(),
    }
}

#[test]
fn frames_match_the_m0_path_pixel_for_pixel() {
    let _gpu = common::gpu_lock();
    let Some(mut renderer) = renderer_or_skip() else {
        return;
    };
    let (source, _) = synthetic_source(20_000, SEED);
    let extent = source.city.extent;
    let input = SceneInput::new(&source.city, &source.files, source.unit_count);
    let scene = SceneData::build(&input, LEAF_CELLS);
    let cameras = three_cameras(extent);

    // M0: selection by hand, hysteresis carried from frame to frame.
    let m0 = M0::upload(&mut renderer, scene);
    let mut previous: Option<Selection> = None;
    let mut want = Vec::new();
    for cam in &cameras {
        let sel = select(
            &m0.scene,
            &view_of(cam),
            Caps::default(),
            &LodParams::default(),
            previous.as_ref(),
        );
        let stats = renderer.render(cam, &m0.batches(&sel));
        assert_eq!(stats.skipped, None);
        want.push((renderer.read_pixels().unwrap(), sel.stats));
        previous = Some(sel);
    }
    for (_, id) in m0.buffers {
        renderer.remove_instances(id);
    }

    // The same city through the worker and MapRenderer.
    let built = synthetic_scene(20_000, SEED);
    let mut map = MapRenderer::new(renderer);
    // Without cross-fades (#112): the cameras jump, and a jump fades from
    // the old picture.
    map.set_lod(LodParams {
        fade_ms: 0.0,
        ..LodParams::default()
    });
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    for (i, cam) in cameras.iter().enumerate() {
        let frame = map.frame(cam, 0.0);
        assert_eq!(frame.render.skipped, None);
        assert_eq!(frame.selection, want[i].1, "camera {i}");
        assert!(frame.render.instances > 0, "camera {i} drew nothing");
        let got = map.renderer().read_pixels().unwrap();
        let differ = got.iter().zip(&want[i].0).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "camera {i}: {differ} bytes differ");
    }
}

fn size_lens(n: usize) -> LensInput {
    LensInput {
        id: LensId::Size,
        height: (0..n).map(|i| 1.0 + (i % 97) as f32).collect(),
        colour: LensColour::Height,
    }
}

/// After every frame: what was drawn is what selection planned, and every
/// array holds exactly the records the snapshot's spans index.
fn check_frame(map: &MapRenderer, frame: &atlas_render::MapFrameStats, what: &str) {
    assert_eq!(frame.render.skipped, None, "{what}");
    assert_eq!(frame.mismatched, 0, "{what}");
    assert_eq!(frame.render.instances, frame.selection.instances, "{what}");
    // The tone map's draw (#113) is the renderer's, not selection's.
    assert_eq!(
        frame.render.draw_calls - frame.render.post_draw_calls,
        frame.selection.draw_calls,
        "{what}"
    );
    assert_eq!(
        frame.render.post_draw_calls,
        map.renderer().post_draw_calls(),
        "{what}"
    );
    assert_eq!(
        frame.render.plate_instances, frame.selection.plate_instances,
        "{what}"
    );
    let data = &map.snapshot().expect("snapshot").data;
    let held: Vec<ArrayId> = map.arrays().collect();
    for a in ArrayId::all(data).into_iter().chain(held) {
        assert_eq!(map.array_len(a), record_count(data, a), "{what}: {a:?}");
    }
}

#[test]
fn diffs_applied_while_flying_keep_buffers_and_spans_together() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(20_000, SEED);
    let mut worker = built.worker;
    let extent = built.extent;
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    let mut map = MapRenderer::new(renderer);
    let mut model = SceneModel::default();

    // A flight: zooming in across the city while the scene changes.
    let flight: Vec<MapCamera> = (0..40)
        .map(|i| {
            let t = f64::from(i) / 39.0;
            camera(
                DVec2::new(w * (0.2 + 0.6 * t), -h * (0.3 + 0.4 * t)),
                (w * 1.2) * (30.0 / (w * 1.2)).powf(t),
                t * 3.0,
                0.4 + 0.7 * t,
            )
        })
        .collect();

    // Inputs that change the scene, one handed to the worker every few
    // frames: a bigger city (every array changes length), a lens switch, a
    // pulse and its end, a smaller city.
    let (bigger, _) = synthetic_source(23_000, SEED + 1);
    let (smaller, _) = synthetic_source(15_000, SEED + 2);
    let mut queue: Vec<DiffBatch> = built.batches;
    let mut now = 0u64;
    let mut applied = 0;
    for (i, cam) in flight.iter().enumerate() {
        now += 50;
        let msg = match i {
            6 => Some(SceneMsg::Update {
                input_version: 2,
                source: bigger.clone(),
                changed: vec![1, 2, 3],
                report: None,
                lens: None,
            }),
            14 => Some(SceneMsg::Lens(size_lens(bigger.files.len()))),
            22 => Some(SceneMsg::Tick),
            28 => Some(SceneMsg::Update {
                input_version: 3,
                source: smaller.clone(),
                changed: vec![7],
                report: None,
                lens: Some(size_lens(smaller.files.len())),
            }),
            36 => Some(SceneMsg::Tick),
            _ => None,
        };
        if let Some(msg) = msg {
            queue.extend(worker.handle(msg, now));
        }
        // At most one batch between two frames, as a busy loop would see.
        if !queue.is_empty() {
            let b = queue.remove(0);
            map.apply(&b, now as f64).unwrap();
            model.apply(&b).unwrap();
            applied += 1;
        }
        if map.snapshot().is_none() {
            continue;
        }
        // A batch arriving between selection and draw: the draw selects
        // again rather than naming the old buffers.
        map.prepare(cam);
        if i % 5 == 4 && !queue.is_empty() {
            let b = queue.remove(0);
            map.apply(&b, now as f64).unwrap();
            model.apply(&b).unwrap();
            applied += 1;
        }
        let frame = map.draw(cam, now as f64);
        check_frame(&map, &frame, &format!("frame {i}"));
        assert_eq!(frame.version, model.version);
        let keys: Vec<ArrayId> = map.arrays().chain(model.arrays.keys().copied()).collect();
        for a in keys {
            assert!(
                map.array_bytes(a) == model.bytes(a),
                "frame {i}: {a:?} differs from the reference consumer"
            );
        }
    }
    assert!(queue.is_empty(), "{} batches left", queue.len());
    assert!(applied >= 8, "only {applied} batches applied");
    assert_eq!(map.version(), worker.version());
    // The size lens was shown: the blend went to slot B.
    assert_eq!(map.animations().lens_target(), 1.0);
}

#[test]
fn a_refused_batch_changes_nothing() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(2_000, SEED);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let version = map.version();
    let key = map.snapshot().unwrap().data.chunks[0].key;
    let a = ArrayId::new(key, ArrayKind::ModuleBlocks);
    let before = map.array_bytes(a).to_vec();
    let rb = a.record_bytes();
    // A replace that fits, then a write past its end: the whole batch goes.
    let bad = DiffBatch {
        version: version + 1,
        diffs: vec![
            SceneDiff::Replace {
                array: a,
                bytes: vec![0; 2 * rb].into(),
                len: 2,
            },
            SceneDiff::Write {
                array: a,
                offset: 2,
                bytes: vec![0; rb].into(),
            },
        ],
    };
    assert_eq!(map.apply(&bad, 0.0), Err(ApplyError::BadWrite { array: a }));
    let stale = DiffBatch {
        version,
        diffs: Vec::new(),
    };
    assert!(matches!(
        map.apply(&stale, 0.0),
        Err(ApplyError::Stale { .. })
    ));
    let plate_lens = DiffBatch {
        version: version + 1,
        diffs: vec![SceneDiff::LensSet {
            slot: atlas_scene::Slot::B,
            array: ArrayId::top(ArrayKind::ModulePlates),
            bytes: Arc::from(Vec::new()),
        }],
    };
    assert!(matches!(
        map.apply(&plate_lens, 0.0),
        Err(ApplyError::BadLensSet { .. })
    ));
    assert_eq!(map.version(), version);
    assert_eq!(map.array_bytes(a), &before[..]);
    let cams = three_cameras(built.extent);
    let frame = map.frame(&cams[0], 0.0);
    check_frame(&map, &frame, "after refusals");

    // Cleared, the map draws the ground only and takes a new build.
    map.clear();
    let frame = map.frame(&cams[0], 0.0);
    assert_eq!(frame.render.instances, 0);
    assert_eq!(frame.render.draw_calls - frame.render.post_draw_calls, 1);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let frame = map.frame(&cams[0], 0.0);
    check_frame(&map, &frame, "after clear");
}

/// A batch that replaces an array and then names it at its old length is
/// refused whole: neither array it touched changes, nor the version. After
/// a good replace, the old buffer is gone and writes sized to the old array
/// are refused.
#[test]
fn a_batch_naming_a_replaced_array_is_refused_whole() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(4_000, SEED);
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    let key = map.snapshot().unwrap().data.chunks[0].key;
    let tower = ArrayId::new(key, ArrayKind::Buildings(Shape::Tower));
    let blocks = ArrayId::new(key, ArrayKind::ModuleBlocks);
    let n = map.array_len(tower);
    assert!(n > 10, "{n} towers");
    let (tower_before, blocks_before) = (
        map.array_bytes(tower).to_vec(),
        map.array_bytes(blocks).to_vec(),
    );
    let version = map.version();
    let half = n / 2;
    let shorter: Arc<[u8]> = map.array_bytes(tower)[..half * tower.record_bytes()].into();
    // Replace two arrays, then a lens set for the old tower length.
    let bad = DiffBatch {
        version: version + 1,
        diffs: vec![
            SceneDiff::Replace {
                array: blocks,
                bytes: vec![0; blocks.record_bytes()].into(),
                len: 1,
            },
            SceneDiff::Replace {
                array: tower,
                bytes: Arc::clone(&shorter),
                len: half as u32,
            },
            SceneDiff::LensSet {
                slot: atlas_scene::Slot::B,
                array: tower,
                bytes: vec![0; n * atlas_scene::record::LENS_ENTRY_BYTES].into(),
            },
        ],
    };
    assert_eq!(
        map.apply(&bad, 0.0),
        Err(ApplyError::BadLensSet { array: tower })
    );
    assert_eq!(map.version(), version);
    assert_eq!(map.array_bytes(tower), &tower_before[..]);
    assert_eq!(map.array_bytes(blocks), &blocks_before[..]);

    // The buffer the towers were drawn from before a good replace.
    let cams = three_cameras(built.extent);
    let street = &cams[2];
    map.prepare(street);
    let old = map
        .batches()
        .iter()
        .map(|b| b.buffer)
        .find(|&id| map.renderer().instance_count(id) == Some(n as u32));
    let good = DiffBatch {
        version: version + 1,
        diffs: vec![SceneDiff::Replace {
            array: tower,
            bytes: shorter,
            len: half as u32,
        }],
    };
    map.apply(&good, 0.0).unwrap();
    assert_eq!(map.array_len(tower), half);
    let old = old.expect("street level draws towers");
    assert_eq!(map.renderer().instance_count(old), None, "old buffer kept");
    // A write sized to the old array now reaches past its end.
    let past = DiffBatch {
        version: version + 2,
        diffs: vec![SceneDiff::Write {
            array: tower,
            offset: half as u32,
            bytes: vec![0; tower.record_bytes()].into(),
        }],
    };
    assert_eq!(
        map.apply(&past, 0.0),
        Err(ApplyError::BadWrite { array: tower })
    );
    assert_eq!(map.version(), version + 1);
}

/// The map decides the zoom level after each selection: a project opens at
/// its opening level and never goes coarser (SDD 4.2, small projects skip
/// levels), and flying down from far away over a larger city only goes finer,
/// from Systems to at least Files.
#[test]
fn zoom_level_follows_the_view_and_small_projects_skip_levels() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut map = MapRenderer::new(renderer);
    for (n, opening) in [
        (1, ZoomLevel::Symbols),
        (29, ZoomLevel::Files),
        (4_000, ZoomLevel::Systems),
    ] {
        map.clear();
        assert_eq!(map.zoom_level(), None);
        let built = synthetic_scene(n, SEED);
        let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
        let centre = DVec2::new(w * 0.5, -h * 0.5);
        let mut now = 0.0;
        for b in &built.batches {
            map.apply(b, now).unwrap();
            now += 16.0;
        }
        assert_eq!(map.zoom_level(), Some(opening), "{n} files");
        // Far away: no coarser than the opening level.
        let far = camera(centre, w.max(h) * 50.0, 0.0, 0.0);
        map.frame(&far, now);
        assert_eq!(map.zoom_level(), Some(opening), "{n} files, far");
        // Down to street level, slowly: never back.
        let mut last = opening;
        let mut levels = vec![opening];
        for i in 0..=200 {
            let t = f64::from(i) / 200.0;
            let d = (w.max(h) * 50.0) * (8.0 / (w.max(h) * 50.0)).powf(t);
            now += 16.0;
            map.frame(&camera(centre, d, 0.0, 0.6), now);
            let z = map.zoom_level().unwrap();
            assert!(z >= last, "{n}: {last:?} to {z:?}");
            if z != last {
                levels.push(z);
            }
            last = z;
        }
        if n == 4_000 {
            assert!(last >= ZoomLevel::Files, "{levels:?}");
        }
        println!("{n} files: {levels:?}");
    }
}

/// In 2D the zoom level follows the view too (#115): zooming down over the
/// 4,000-file city steps from Systems to Code and never back. From straight above no facade shows, so the Symbols to Code step
/// measures the centre building's width instead.
#[test]
fn zoom_level_steps_down_to_code_in_2d() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let mut map = MapRenderer::new(renderer);
    map.animations_mut().set_flat(1.0);
    let built = synthetic_scene(4_000, SEED);
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    let mut now = 0.0;
    for b in &built.batches {
        map.apply(b, now).unwrap();
        now += 16.0;
    }
    let top_down = |d: f64| MapCamera {
        projection: atlas_render::Projection::TopDown,
        ..camera(centre, d, 0.7, 0.6)
    };
    let far = w.max(h) * 50.0;
    map.frame(&top_down(far), now);
    assert_eq!(map.zoom_level(), Some(ZoomLevel::Systems));
    let mut last = ZoomLevel::Systems;
    let mut levels = vec![last];
    for i in 0..=300 {
        let t = f64::from(i) / 300.0;
        now += 16.0;
        map.frame(&top_down(far * (1.0 / far).powf(t)), now);
        let z = map.zoom_level().unwrap();
        assert!(z >= last, "{last:?} to {z:?}");
        if z != last {
            levels.push(z);
        }
        last = z;
    }
    for _ in 0..60 {
        now += 16.0;
        map.frame(&top_down(1.0), now);
    }
    println!("2D: {levels:?}, then {:?}", map.zoom_level());
    assert_eq!(map.zoom_level(), Some(ZoomLevel::Code), "{levels:?}");
    // Symbols may be passed over: in 2D both the Files to Symbols and the
    // Symbols to Code steps measure the centre building's width (240 px,
    // then 70% of the view height), so a wide building at the centre can
    // meet both when the Files stay ends, and the level settles at Code.
    for z in [ZoomLevel::Modules, ZoomLevel::Files] {
        assert!(levels.contains(&z), "{levels:?}");
    }
}

/// One switch between 3D and 2D at the same camera, at every zoom,
/// changes the level at most once, and it then stays put: no flipping back
/// and forth. Switching every frame is held to one change per 200 ms
/// (decision 0031).
#[test]
fn switching_2d_and_3d_does_not_flip_the_level() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_low_or_skip() else {
        return;
    };
    let mut map = MapRenderer::new(renderer);
    let built = synthetic_scene(4_000, SEED);
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    let centre = DVec2::new(w * 0.5, -h * 0.5);
    let mut now = 0.0;
    for b in &built.batches {
        map.apply(b, now).unwrap();
        now += 16.0;
    }
    let far = w.max(h) * 50.0;
    let (mut switched, mut toggled) = (0, 0);
    for i in 0..=40 {
        let d = far * (1.0 / far).powf(f64::from(i) / 40.0);
        let three = camera(centre, d, 0.7, 0.6);
        let two = MapCamera {
            projection: atlas_render::Projection::TopDown,
            ..three
        };
        // Hold each mode for a second, three times over.
        let mut run = |camera: &MapCamera, now: &mut f64| {
            let start = map.zoom_level();
            let mut changes = 0;
            let mut last = start;
            for _ in 0..60 {
                *now += 16.0;
                map.frame(camera, *now);
                if map.zoom_level() != last {
                    changes += 1;
                    last = map.zoom_level();
                }
            }
            (changes, last)
        };
        run(&three, &mut now);
        let mut after = Vec::new();
        for camera in [&two, &three, &two] {
            let (changes, level) = run(camera, &mut now);
            assert!(changes <= 1, "distance {d:.1}: {changes} changes");
            switched += changes;
            after.push(level);
        }
        // The same camera in the same mode lands on the same level.
        let (_, back_in_3d) = run(&three, &mut now);
        assert_eq!(after[0], after[2], "distance {d:.1}");
        assert_eq!(after[1], back_in_3d, "distance {d:.1}");

        // Every frame: held to the minimum stay.
        let mut changes: Vec<f64> = Vec::new();
        let mut last = map.zoom_level();
        for k in 0..60 {
            now += 16.0;
            map.frame(if k % 2 == 0 { &two } else { &three }, now);
            if map.zoom_level() != last {
                changes.push(now);
                last = map.zoom_level();
            }
        }
        for pair in changes.windows(2) {
            assert!(pair[1] - pair[0] >= 200.0, "distance {d:.1}: {changes:?}");
        }
        toggled = toggled.max(changes.len());
    }
    println!(
        "level changes from single switches over 41 zooms: {switched}; \
         most over 960 ms of switching every frame: {toggled}"
    );
}

/// #102 with #112: a file saved while tiles cross-fade rebuilds one chunk;
/// the tile tree stays the same, so the fades carry on through the update,
/// and every frame still draws what selection planned from the new arrays.
#[test]
fn fades_carry_on_through_a_chunk_rebuild() {
    let _gpu = common::gpu_lock();
    let Some(renderer) = renderer_or_skip() else {
        return;
    };
    let built = synthetic_scene(120_000, SEED);
    let mut worker = built.worker;
    let source = built.source;
    let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
    let mut map = MapRenderer::new(renderer);
    for b in &built.batches {
        map.apply(b, 0.0).unwrap();
    }
    assert!(map.snapshot().unwrap().data.chunks.len() > 1);
    // Zoom in steadily: tiles change level and fade.
    let mut now = 1_000.0;
    let mut updated = false;
    let mut faded_after = 0;
    for i in 0..240 {
        let t = f64::from(i) / 239.0;
        let cam = camera(
            DVec2::new(w * 0.5, -h * 0.5),
            (w * 1.5) * (60.0 / (w * 1.5)).powf(t),
            0.3,
            0.8,
        );
        let frame = map.frame(&cam, now);
        check_frame(&map, &frame, &format!("frame {i}"));
        if updated && frame.selection.fades > 0 {
            faded_after += 1;
        }
        if !updated && frame.selection.fades > 0 && i > 20 {
            // A file saved mid-fade: one building taller.
            let mut city = (*source.city).clone();
            city.buildings[17].height = 39.0;
            let new = atlas_scene::SceneSource {
                city: Arc::new(city),
                ..source.clone()
            };
            let before = map.snapshot().unwrap().data.clone();
            for b in worker.handle(
                SceneMsg::Update {
                    input_version: 2,
                    source: new,
                    changed: vec![17],
                    report: None,
                    lens: None,
                },
                now as u64,
            ) {
                map.apply(&b, now).unwrap();
            }
            let after = &map.snapshot().unwrap().data;
            assert_eq!(after.tiles, before.tiles, "one chunk rebuilt, same tiles");
            assert!(
                after
                    .chunks
                    .iter()
                    .zip(&before.chunks)
                    .any(|(a, b)| !Arc::ptr_eq(a, b)),
                "a chunk was rebuilt"
            );
            // The very next frame continues the fade that was running.
            let next = map.frame(&cam, now + 1.0);
            check_frame(&map, &next, "right after the update");
            assert!(next.selection.fades > 0, "the fade was cut short");
            updated = true;
        }
        now += 16.0;
    }
    assert!(updated, "no fade to update during");
    assert!(faded_after > 0);
}
