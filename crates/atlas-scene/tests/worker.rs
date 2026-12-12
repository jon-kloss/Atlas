//! Scene worker and diffs (#101): replaying the diffs gives exactly the
//! arrays of a direct build, stages arrive in order and each is drawable,
//! lens switches respect the blend, updates replace only what changed, and
//! stale inputs are dropped.

mod common;

use std::sync::Arc;
use std::time::Instant;

use atlas_core::NodeId;
use atlas_layout::{BatchReport, City, Moved, SyntheticParams, TileTree, generate};
use atlas_scene::record::{BUILDING_RECORD_BYTES, building};
use atlas_scene::{
    ArrayId, BLEND_MS, BatchKind, BuildingFlags, Caps, ColourSource, DiffBatch, LensColour, LensId,
    LensInput, LensPlan, LensSet, LensValues, LodParams, PULSE_MS, SceneData, SceneDiff,
    SceneInput, SceneModel, SceneMsg, SceneSource, SceneStage, SceneWorker, Slot, ThemeRamps,
    WorkerConfig, build_lens_set, diff_channel, encode_scene, select, synthetic_input,
    synthetic_unit_count,
};

const LEAF: u32 = 64;

fn source(buildings: u32, seed: u64) -> SceneSource {
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    SceneSource {
        unit_count: synthetic_unit_count(&city),
        files: files.into(),
        city: Arc::new(city),
    }
}

fn worker() -> SceneWorker {
    SceneWorker::new(WorkerConfig {
        leaf_cells: LEAF,
        ramps: ThemeRamps::NIGHT,
    })
}

fn lines(n: usize, seed: u64) -> Arc<[f32]> {
    let mut rng = common::Rng(seed);
    (0..n).map(|_| rng.log_range(1.0, 5_000.0) as f32).collect()
}

fn size_lens(n: usize, seed: u64) -> LensInput {
    LensInput {
        id: LensId::Size,
        height: lines(n, seed),
        colour: LensColour::Height,
    }
}

fn structure_lens(src: &SceneSource, seed: u64) -> LensInput {
    LensInput {
        id: LensId::Structure,
        height: lines(src.files.len(), seed),
        colour: LensColour::Category(src.files.iter().map(|f| f.unit).collect()),
    }
}

/// The direct build of a source, and a lens set over it built without the
/// worker.
fn direct(src: &SceneSource) -> SceneData {
    let input = SceneInput::new(&src.city, &src.files, src.unit_count);
    SceneData::build(&input, TileTree::build(&src.city, LEAF))
}

fn direct_set(src: &SceneSource, data: &SceneData, lens: &LensInput) -> LensSet {
    let input = SceneInput::new(&src.city, &src.files, src.unit_count);
    let plan = LensPlan::new(&input, data);
    let values = LensValues {
        height: &lens.height,
        colour: match &lens.colour {
            LensColour::Category(c) => ColourSource::Category(c),
            LensColour::Sequential(c) => ColourSource::Sequential(c),
            LensColour::Height => ColourSource::Sequential(&lens.height),
        },
    };
    build_lens_set(&input, &plan, data, &values, ThemeRamps::NIGHT).unwrap()
}

fn apply_all(model: &mut SceneModel, batches: &[DiffBatch]) {
    for b in batches {
        model.apply(b).unwrap();
    }
}

fn assert_arrays(model: &SceneModel, want: &[Vec<u8>]) {
    for a in ArrayId::ALL {
        assert!(
            model.bytes(a) == want[a.index()].as_slice(),
            "{a:?}: {} bytes, want {}",
            model.bytes(a).len(),
            want[a.index()].len()
        );
    }
}

fn build_msg(v: u64, src: &SceneSource, lens: Option<LensInput>) -> SceneMsg {
    SceneMsg::Build {
        input_version: v,
        source: src.clone(),
        lens,
        upto: SceneStage::Measured,
    }
}

fn stages(batches: &[DiffBatch]) -> Vec<SceneStage> {
    batches
        .iter()
        .flat_map(|b| &b.diffs)
        .filter_map(|d| match d {
            SceneDiff::Stage(s) => Some(*s),
            _ => None,
        })
        .collect()
}

#[test]
fn build_replays_to_the_direct_build() {
    let src = source(8_000, 3);
    let data = direct(&src);

    let mut w = worker();
    let batches = w.handle(build_msg(1, &src, None), 0);
    let mut m = SceneModel::default();
    apply_all(&mut m, &batches);
    assert_arrays(&m, &encode_scene(&data, [None, None]));
    assert_eq!(m.stage, Some(SceneStage::Measured));
    assert_eq!(m.shown, Some(Slot::A));
    assert_eq!(m.version, batches.len() as u64);
    // The snapshot is the same scene as the direct build.
    let snap = m.snapshot.as_ref().unwrap();
    assert_eq!(snap.data.nodes, data.nodes);
    assert_eq!(snap.data.tree, data.tree);

    // With a lens, both slots hold it.
    let lens = structure_lens(&src, 9);
    let set = direct_set(&src, &data, &lens);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens)), 0));
    assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
}

/// Every range a selection asks for lies inside the arrays the model holds.
fn assert_drawable(m: &SceneModel, extent: (u32, u32)) {
    let data = &m.snapshot.as_ref().unwrap().data;
    let size = f64::from(extent.0.max(extent.1));
    let cams = [
        common::Cam::new(common::centre(extent), size, 0.0, 0.0),
        common::Cam::new(common::centre(extent), size * 0.05, 0.4, 0.9),
    ];
    for cam in cams {
        let sel = select(
            data,
            &cam.view(),
            Caps::default(),
            &LodParams::default(),
            None,
        );
        for b in sel.batches.iter().chain(&sel.plates) {
            let array = match b.kind {
                BatchKind::Buildings(s) => ArrayId::Buildings(s),
                BatchKind::ModuleBlocks => ArrayId::ModuleBlocks,
                BatchKind::DistrictBlocks => ArrayId::DistrictBlocks,
                BatchKind::DistrictPlates => ArrayId::DistrictPlates,
                BatchKind::ModulePlates => ArrayId::ModulePlates,
            };
            assert!(
                b.range.end as usize <= m.len(array),
                "{array:?} {:?} past {} at {:?}",
                b.range,
                m.len(array),
                m.stage
            );
        }
        if m.stage == Some(SceneStage::Ground) {
            assert!(sel.batches.is_empty(), "the ground stage draws plates only");
            assert!(!sel.plates.is_empty(), "the ground stage draws the plates");
        }
    }
}

#[test]
fn stages_arrive_in_order_and_each_is_drawable() {
    let src = source(20_000, 4);
    let mut w = worker();
    let batches = w.handle(build_msg(1, &src, Some(size_lens(20_000, 2))), 0);
    assert_eq!(
        stages(&batches),
        vec![
            SceneStage::Ground,
            SceneStage::Plots,
            SceneStage::Buildings,
            SceneStage::Measured
        ]
    );
    assert_eq!(batches.len(), 4, "one batch per stage");
    let mut m = SceneModel::default();
    for b in &batches {
        m.apply(b).unwrap();
        assert_drawable(&m, src.city.extent);
    }
    // Ground holds plates only; plots are flat; buildings stand at height 1.
    let mut m = SceneModel::default();
    m.apply(&batches[0]).unwrap();
    assert!(m.len(ArrayId::DistrictPlates) > 0 && m.len(ArrayId::ModulePlates) > 0);
    assert_eq!(m.len(ArrayId::Buildings(atlas_scene::Shape::Tower)), 0);
    let height_a = |m: &SceneModel, a: ArrayId| -> Vec<f32> {
        m.bytes(a)
            .as_chunks::<BUILDING_RECORD_BYTES>()
            .0
            .iter()
            .map(|r| f32::from_le_bytes(r[building::HEIGHT_A..][..4].try_into().unwrap()))
            .collect()
    };
    let tower = ArrayId::Buildings(atlas_scene::Shape::Tower);
    m.apply(&batches[1]).unwrap();
    assert!(
        height_a(&m, tower)
            .iter()
            .all(|&h| h == atlas_scene::FLAT_HEIGHT)
    );
    m.apply(&batches[2]).unwrap();
    assert!(height_a(&m, tower).iter().all(|&h| h == 1.0));

    // A build can stop at a stage and be measured later.
    let mut w = worker();
    let mut b = w.handle(
        SceneMsg::Build {
            input_version: 1,
            source: src.clone(),
            lens: None,
            upto: SceneStage::Buildings,
        },
        0,
    );
    assert_eq!(stages(&b).last(), Some(&SceneStage::Buildings));
    b.extend(w.handle(SceneMsg::Measure(None), 10));
    let mut m = SceneModel::default();
    apply_all(&mut m, &b);
    assert_eq!(m.stage, Some(SceneStage::Measured));
    assert_arrays(&m, &encode_scene(&direct(&src), [None, None]));
}

#[test]
fn lens_switch_writes_the_hidden_slot_and_replays_exactly() {
    let src = source(10_000, 5);
    let data = direct(&src);
    let structure = structure_lens(&src, 1);
    let size = size_lens(10_000, 2);
    let s_set = direct_set(&src, &data, &structure);
    let z_set = direct_set(&src, &data, &size);

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(structure)), 0));
    let b = w.handle(SceneMsg::Lens(size), 1_000);
    assert_eq!(b.len(), 1);
    for d in &b[0].diffs {
        match d {
            SceneDiff::LensSet { slot, .. } => assert_eq!(*slot, Slot::B),
            SceneDiff::Show { slot } => assert_eq!(*slot, Slot::B),
            other => panic!("unexpected {other:?}"),
        }
    }
    apply_all(&mut m, &b);
    assert_eq!(m.shown, Some(Slot::B));
    assert_arrays(&m, &encode_scene(&data, [Some(&s_set), Some(&z_set)]));
}

#[test]
fn a_switch_during_a_blend_waits_for_it_to_end() {
    let src = source(10_000, 6);
    let data = direct(&src);
    let first = structure_lens(&src, 1);
    let size = size_lens(10_000, 2);
    let again = structure_lens(&src, 3);
    let z_set = direct_set(&src, &data, &size);
    let a_set = direct_set(&src, &data, &again);

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(first)), 0));
    apply_all(&mut m, &w.handle(SceneMsg::Lens(size), 1_000));
    let slot_b = m.clone();
    // Mid-blend: nothing is written, so both slots stay valid.
    assert!(w.handle(SceneMsg::Lens(again), 1_100).is_empty());
    assert_eq!(w.next_deadline(), Some(1_000 + BLEND_MS));
    assert!(w.handle(SceneMsg::Tick, 1_000 + BLEND_MS - 1).is_empty());
    let b = w.handle(SceneMsg::Tick, 1_000 + BLEND_MS);
    assert_eq!(b.len(), 1);
    assert!(b[0].diffs.iter().all(|d| matches!(
        d,
        SceneDiff::LensSet { slot: Slot::A, .. } | SceneDiff::Show { slot: Slot::A }
    )));
    apply_all(&mut m, &b);
    assert_eq!(m.shown, Some(Slot::A));
    assert_arrays(&m, &encode_scene(&data, [Some(&a_set), Some(&z_set)]));
    // Slot B (shown during the blend) was never touched.
    for a in ArrayId::ALL {
        let (h, c) = a.slot_offsets(Slot::B);
        let rb = a.record_bytes();
        for (x, y) in m
            .bytes(a)
            .chunks_exact(rb)
            .zip(slot_b.bytes(a).chunks_exact(rb))
        {
            assert_eq!(x[h..h + 4], y[h..h + 4]);
            assert_eq!(x[c..c + 4], y[c..c + 4]);
        }
    }
    assert_eq!(w.next_deadline(), None);
}

/// The source with file `f`'s building taller: a change to one file.
fn with_height(src: &SceneSource, f: usize, height: f32) -> SceneSource {
    let mut city: City = (*src.city).clone();
    city.buildings[f].height = height;
    SceneSource {
        city: Arc::new(city),
        files: src.files.clone(),
        unit_count: src.unit_count,
    }
}

fn flags_of(m: &SceneModel, file: u32) -> u32 {
    for s in atlas_scene::Shape::ALL {
        for r in m
            .bytes(ArrayId::Buildings(s))
            .as_chunks::<BUILDING_RECORD_BYTES>()
            .0
        {
            let id = u32::from_le_bytes(r[building::ID..][..4].try_into().unwrap());
            if id == file + 1 {
                return u32::from_le_bytes(r[building::FLAGS..][..4].try_into().unwrap());
            }
        }
    }
    panic!("file {file} not found");
}

const UPDATING_BIT: u32 = (BuildingFlags::UPDATING.0 as u32) << 8;

#[test]
fn an_update_replaces_what_changed_pulses_and_replays_exactly() {
    let src = source(10_000, 7);
    let f = src
        .files
        .iter()
        .position(|x| x.shape == atlas_scene::Shape::Tower)
        .unwrap();
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, None), 0));

    let new = with_height(&src, f, 37.0);
    let b = w.handle(
        SceneMsg::Update {
            input_version: 2,
            source: new.clone(),
            changed: vec![f as u32],
            report: None,
            lens: None,
        },
        5_000,
    );
    assert_eq!(b.len(), 1);
    let replaced: Vec<ArrayId> = b[0]
        .diffs
        .iter()
        .filter_map(|d| match d {
            SceneDiff::Replace { array, .. } => Some(*array),
            _ => None,
        })
        .collect();
    assert!(replaced.contains(&ArrayId::Buildings(atlas_scene::Shape::Tower)));
    assert!(!replaced.contains(&ArrayId::DistrictPlates));
    assert!(!replaced.contains(&ArrayId::ModulePlates));
    assert!(!replaced.contains(&ArrayId::Buildings(atlas_scene::Shape::Ghost)));
    apply_all(&mut m, &b);
    assert_ne!(
        flags_of(&m, f as u32) & UPDATING_BIT,
        0,
        "the changed file pulses"
    );
    assert_eq!(w.next_deadline(), Some(5_000 + PULSE_MS));

    let data = direct(&new);
    let clear = w.handle(SceneMsg::Tick, 5_000 + PULSE_MS);
    assert_eq!(clear.len(), 1);
    assert!(
        clear[0]
            .diffs
            .iter()
            .all(|d| matches!(d, SceneDiff::Write { .. }))
    );
    apply_all(&mut m, &clear);
    assert_eq!(flags_of(&m, f as u32) & UPDATING_BIT, 0);
    assert_arrays(&m, &encode_scene(&data, [None, None]));

    // Arrays written since the last update (the pulse end) are replaced
    // once; after that an update with nothing new replaces nothing.
    for (v, t) in [(3, 6_000), (4, 7_000)] {
        let b = w.handle(
            SceneMsg::Update {
                input_version: v,
                source: new.clone(),
                changed: Vec::new(),
                report: None,
                lens: None,
            },
            t,
        );
        let replaced = b[0]
            .diffs
            .iter()
            .filter(|d| matches!(d, SceneDiff::Replace { .. }))
            .count();
        if v == 4 {
            assert_eq!(replaced, 0);
        }
        apply_all(&mut m, &b);
    }
    assert_arrays(&m, &encode_scene(&data, [None, None]));
}

#[test]
fn an_update_with_a_lens_and_a_layout_report_replays_exactly() {
    let mut src = source(10_000, 8);
    // Node ids, so a layout report can name files.
    let mut city: City = (*src.city).clone();
    city.building_nodes = (0..city.buildings.len() as u64)
        .map(|i| NodeId(1_000 + i))
        .collect();
    src.city = Arc::new(city);
    let lens = size_lens(10_000, 4);

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens)), 0));
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Lens(structure_lens(&src, 5)), 10),
    );

    let new = with_height(&src, 3, 12.0);
    let new_lens = size_lens(10_000, 6);
    let report = BatchReport {
        moved: vec![Moved {
            node: NodeId(1_000 + 42),
            from: None,
            to: None,
        }],
        ..BatchReport::default()
    };
    let b = w.handle(
        SceneMsg::Update {
            input_version: 2,
            source: new.clone(),
            changed: vec![3],
            report: Some(report),
            lens: Some(new_lens.clone()),
        },
        20,
    );
    apply_all(&mut m, &b);
    assert_ne!(flags_of(&m, 42) & UPDATING_BIT, 0, "the moved file pulses");
    assert_ne!(flags_of(&m, 3) & UPDATING_BIT, 0);
    assert_eq!(flags_of(&m, 4) & UPDATING_BIT, 0);
    apply_all(&mut m, &w.handle(SceneMsg::Tick, 20 + PULSE_MS));
    let data = direct(&new);
    let set = direct_set(&new, &data, &new_lens);
    assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
    assert_eq!(m.shown, Some(Slot::B), "the shown slot survives an update");
}

#[test]
fn stale_inputs_are_dropped_and_versions_rise() {
    let src = source(5_000, 9);
    let mut w = worker();
    let mut all = w.handle(build_msg(5, &src, None), 0);
    let older = with_height(&src, 0, 30.0);
    // An older input finishing later is stale.
    assert!(w.handle(build_msg(4, &older, None), 1).is_empty());
    assert!(
        w.handle(
            SceneMsg::Update {
                input_version: 5,
                source: older,
                changed: vec![0],
                report: None,
                lens: None,
            },
            2,
        )
        .is_empty()
    );
    all.extend(w.handle(build_msg(6, &src, None), 3));
    let versions: Vec<u64> = all.iter().map(|b| b.version).collect();
    assert!(
        versions.windows(2).all(|v| v[1] == v[0] + 1),
        "{versions:?}"
    );
    // The consumer refuses a stale batch whole.
    let mut m = SceneModel::default();
    apply_all(&mut m, &all);
    assert!(m.apply(&all[0]).is_err());
    assert_arrays(&m, &encode_scene(&direct(&src), [None, None]));
}

/// A digest of a batch stream: versions, diff kinds and every byte.
fn digest(batches: &[DiffBatch]) -> Vec<(u64, String, u64)> {
    batches
        .iter()
        .flat_map(|b| {
            b.diffs.iter().map(move |d| {
                let (kind, h) = match d {
                    SceneDiff::Replace { array, bytes, len } => (
                        format!("replace {array:?} {len}"),
                        atlas_scene::record::fnv1a(bytes),
                    ),
                    SceneDiff::Write {
                        array,
                        offset,
                        bytes,
                    } => (
                        format!("write {array:?} {offset}"),
                        atlas_scene::record::fnv1a(bytes),
                    ),
                    SceneDiff::LensSet { slot, array, bytes } => (
                        format!("lens {slot:?} {array:?}"),
                        atlas_scene::record::fnv1a(bytes),
                    ),
                    SceneDiff::Snapshot(s) => (
                        format!("snapshot {} {}", s.version, s.data.building_count()),
                        0,
                    ),
                    other => (format!("{other:?}"), 0),
                };
                (b.version, kind, h)
            })
        })
        .collect()
}

#[test]
fn diff_streams_are_deterministic() {
    let run = || {
        let src = source(6_000, 10);
        let mut w = worker();
        let mut out = w.handle(build_msg(1, &src, Some(size_lens(6_000, 1))), 0);
        out.extend(w.handle(SceneMsg::Lens(structure_lens(&src, 2)), 5));
        out.extend(w.handle(
            SceneMsg::Update {
                input_version: 2,
                source: with_height(&src, 10, 20.0),
                changed: vec![10],
                report: None,
                lens: None,
            },
            50,
        ));
        out.extend(w.handle(SceneMsg::Tick, 50 + PULSE_MS));
        out
    };
    let (a, b) = (run(), run());
    assert!(!a.is_empty());
    assert_eq!(digest(&a), digest(&b));
}

#[test]
fn the_consumer_polls_without_a_worker_thread() {
    // What the web build does: the caller runs the worker, the frame loop
    // only ever calls `try_recv`.
    let src = source(4_000, 11);
    let (tx, mut rx) = diff_channel();
    let mut w = worker();
    w.handle_with(build_msg(1, &src, None), 0, &mut |b| {
        assert!(tx.send(b));
    });
    let mut m = SceneModel::default();
    let mut n = 0;
    while let Some(b) = rx.try_recv() {
        m.apply(&b).unwrap();
        n += 1;
    }
    assert_eq!(n, 4);
    assert!(rx.try_recv().is_none());
    assert_arrays(&m, &encode_scene(&direct(&src), [None, None]));
}

#[test]
fn floor_writes_reach_the_table_and_the_strip_fields() {
    let src = source(3_000, 12);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, None), 0));
    let words: Arc<[u32]> = vec![0xFFFF, 0x1_8000, 0xFFFF].into();
    let b = w.handle(
        SceneMsg::Floors {
            offset: 1,
            words,
            strips: vec![(7, 1 << 8 | 1), (8, 2 << 8 | 2)],
        },
        0,
    );
    apply_all(&mut m, &b);
    assert_eq!(m.floors, vec![0, 0xFFFF, 0x1_8000, 0xFFFF]);
    let strip_of = |file: u32| {
        for s in atlas_scene::Shape::ALL {
            for r in m
                .bytes(ArrayId::Buildings(s))
                .as_chunks::<BUILDING_RECORD_BYTES>()
                .0
            {
                if u32::from_le_bytes(r[building::ID..][..4].try_into().unwrap()) == file + 1 {
                    return u32::from_le_bytes(r[building::STRIP..][..4].try_into().unwrap());
                }
            }
        }
        unreachable!()
    };
    assert_eq!(strip_of(7), 1 << 8 | 1);
    assert_eq!(strip_of(8), 2 << 8 | 2);
    assert_eq!(strip_of(9), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_worker_thread_delivers_every_stage_and_the_pulse_end() {
    let src = source(5_000, 13);
    let (handle, mut rx) = atlas_scene::spawn(worker());
    assert!(handle.send(build_msg(1, &src, None)));
    let new = with_height(&src, 1, 25.0);
    assert!(handle.send(SceneMsg::Update {
        input_version: 2,
        source: new.clone(),
        changed: vec![1],
        report: None,
        lens: None,
    }));
    let mut m = SceneModel::default();
    let start = Instant::now();
    let want = encode_scene(&direct(&new), [None, None]);
    // Polls like a frame loop until the pulse has been cleared.
    loop {
        while let Some(b) = rx.try_recv() {
            m.apply(&b).unwrap();
        }
        if m.version >= 6 {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 30,
            "worker stalled at {}",
            m.version
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // 4 build stages, the update, the pulse end.
    assert_eq!(m.version, 6);
    assert_arrays(&m, &want);
    handle.shutdown();
}

/// #101 acceptance: one changed file in a 100,000-building scene produces
/// its diffs in under 150 ms. Timed, so run on demand:
/// `cargo test --release -p atlas-scene --test worker -- --ignored --nocapture`.
#[test]
#[ignore = "timing; run on demand"]
fn update_timing_100k() {
    let src = source(100_000, 14);
    let lens = size_lens(100_000, 3);
    let mut w = worker();
    let t = Instant::now();
    let b = w.handle(build_msg(1, &src, Some(lens.clone())), 0);
    let build = t.elapsed();
    assert_eq!(b.len(), 4);
    let mut times = Vec::new();
    for i in 0..10u64 {
        let f = (i * 7_919) as usize % 100_000;
        let new = with_height(&src, f, 5.0 + i as f32);
        let mut l = lens.height.to_vec();
        l[f] += 100.0;
        let t = Instant::now();
        let b = w.handle(
            SceneMsg::Update {
                input_version: 2 + i,
                source: new,
                changed: vec![f as u32],
                report: None,
                lens: Some(LensInput {
                    id: LensId::Size,
                    height: l.into(),
                    colour: LensColour::Height,
                }),
            },
            1_000 * i,
        );
        times.push(t.elapsed());
        assert_eq!(b.len(), 1);
    }
    times.sort();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    println!(
        "100,000 buildings: full build to measured {:.1} ms; one-file update median {:.1} ms, max {:.1} ms",
        ms(build),
        ms(times[times.len() / 2]),
        ms(times[times.len() - 1])
    );
    assert!(times[times.len() - 1].as_millis() < 150);
}

#[test]
fn a_lens_before_the_buildings_exist_waits_for_them() {
    // Review of #176: a lens at the ground stage used to panic.
    let src = source(4_000, 15);
    let lens = size_lens(4_000, 1);
    let mut w = worker();
    let mut m = SceneModel::default();
    let ground = |v| SceneMsg::Build {
        input_version: v,
        source: src.clone(),
        lens: None,
        upto: SceneStage::Ground,
    };
    apply_all(&mut m, &w.handle(ground(1), 0));
    assert!(w.handle(SceneMsg::Lens(lens.clone()), 1).is_empty());
    assert!(
        w.handle(SceneMsg::Measure(Some(lens.clone())), 2)
            .is_empty()
    );
    // The next update builds and measures with the kept lens.
    apply_all(
        &mut m,
        &w.handle(
            SceneMsg::Update {
                input_version: 2,
                source: src.clone(),
                changed: Vec::new(),
                report: None,
                lens: None,
            },
            3,
        ),
    );
    let data = direct(&src);
    let set = direct_set(&src, &data, &lens);
    assert_eq!(m.stage, Some(SceneStage::Measured));
    assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
}

#[test]
fn a_build_stopped_at_plots_can_be_measured() {
    let src = source(4_000, 16);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(
        &mut m,
        &w.handle(
            SceneMsg::Build {
                input_version: 1,
                source: src.clone(),
                lens: None,
                upto: SceneStage::Plots,
            },
            0,
        ),
    );
    assert_eq!(m.stage, Some(SceneStage::Plots));
    apply_all(&mut m, &w.handle(SceneMsg::Measure(None), 1));
    assert_eq!(m.stage, Some(SceneStage::Measured));
    assert_arrays(&m, &encode_scene(&direct(&src), [None, None]));
}

#[test]
fn a_measure_overtakes_a_waiting_switch() {
    let src = source(4_000, 17);
    let data = direct(&src);
    let z = structure_lens(&src, 9);
    let z_set = direct_set(&src, &data, &z);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(
        &mut m,
        &w.handle(build_msg(1, &src, Some(size_lens(4_000, 1))), 0),
    );
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Lens(structure_lens(&src, 2)), 0),
    );
    assert!(
        w.handle(SceneMsg::Lens(size_lens(4_000, 3)), 100)
            .is_empty()
    );
    apply_all(&mut m, &w.handle(SceneMsg::Measure(Some(z)), 200));
    assert_eq!(w.next_deadline(), None);
    assert!(w.handle(SceneMsg::Tick, 400).is_empty());
    assert_arrays(&m, &encode_scene(&data, [Some(&z_set), Some(&z_set)]));
}

#[test]
fn update_values_that_do_not_fit_keep_the_lens() {
    let src = source(4_000, 18);
    let lens = size_lens(4_000, 1);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens.clone())), 0));
    apply_all(
        &mut m,
        &w.handle(
            SceneMsg::Update {
                input_version: 2,
                source: src.clone(),
                changed: Vec::new(),
                report: None,
                lens: Some(size_lens(10, 2)),
            },
            1,
        ),
    );
    assert!(w.last_error().is_some());
    let data = direct(&src);
    let set = direct_set(&src, &data, &lens);
    assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
}

/// A theme switch (#108): after `set_ramps`, sending the shown lens again
/// writes a lens set in the new theme's ramp into the hidden slot, and
/// nothing else.
#[test]
fn new_ramps_reach_the_next_lens_set() {
    let src = source(10_000, 5);
    let data = direct(&src);
    let size = size_lens(10_000, 2);
    let mut w = worker();
    assert_eq!(w.ramps(), ThemeRamps::NIGHT);
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(size.clone())), 0));

    w.set_ramps(ThemeRamps::BLUEPRINT);
    assert_eq!(w.ramps(), ThemeRamps::BLUEPRINT);
    let b = w.handle(SceneMsg::Lens(size.clone()), 1_000);
    assert_eq!(b.len(), 1);
    for d in &b[0].diffs {
        assert!(
            matches!(
                d,
                SceneDiff::LensSet { slot: Slot::B, .. } | SceneDiff::Show { slot: Slot::B }
            ),
            "only the hidden slot's lens set: {d:?}"
        );
    }
    apply_all(&mut m, &b);

    let input = SceneInput::new(&src.city, &src.files, src.unit_count);
    let plan = LensPlan::new(&input, &data);
    let values = LensValues {
        height: &size.height,
        colour: ColourSource::Sequential(&size.height),
    };
    let night = build_lens_set(&input, &plan, &data, &values, ThemeRamps::NIGHT).unwrap();
    let blue = build_lens_set(&input, &plan, &data, &values, ThemeRamps::BLUEPRINT).unwrap();
    assert_ne!(
        night.buildings, blue.buildings,
        "the ramps colour differently"
    );
    assert_arrays(&m, &encode_scene(&data, [Some(&night), Some(&blue)]));
}
