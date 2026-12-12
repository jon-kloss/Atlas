//! Scene worker and diffs (#101): replaying the diffs gives exactly the
//! arrays of a direct build, stages arrive in order and each is drawable,
//! lens switches respect the blend, updates replace only what changed, and
//! stale inputs are dropped.

mod common;

use std::sync::Arc;
use std::time::Instant;

use atlas_core::NodeId;
use std::collections::BTreeMap;

use atlas_layout::{BatchReport, City, Moved, SyntheticParams, generate};
use atlas_scene::record::{BUILDING_RECORD_BYTES, building};
use atlas_scene::{
    ArrayId, ArrayKind, BLEND_MS, BuildingFlags, BuildingIds, Caps, ColourSource, DiffBatch,
    LensColour, LensId, LensInput, LensPlan, LensSet, LensValues, LodParams, PULSE_MS, SceneData,
    SceneDiff, SceneInput, SceneModel, SceneMsg, SceneSource, SceneStage, SceneWorker, Slot,
    TOP_CHUNK, ThemeRamps, WorkerConfig, build_lens_set, diff_channel, encode_scene, select,
    synthetic_input, synthetic_unit_count,
};

const LEAF: u32 = 64;

fn source(buildings: u32, seed: u64) -> SceneSource {
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    let mut city = city;
    // Node ids in (module, node) order, as a real city has them, so an
    // update can match files across removals and additions.
    // Spaced by two, so a file added after another can take the id in
    // between and keep the order.
    city.building_nodes = (0..city.buildings.len() as u64)
        .map(|i| NodeId(1_000 + 2 * i))
        .collect();
    SceneSource {
        unit_count: synthetic_unit_count(&city),
        files: files.into(),
        city: Arc::new(city),
    }
}

/// `src` without file `f`.
fn removed(src: &SceneSource, f: usize) -> SceneSource {
    edited(src, |c, files| {
        c.buildings.remove(f);
        c.building_nodes.remove(f);
        files.remove(f);
    })
}

/// `src` with a new file right after file `like` (at index `like + 1`), a
/// copy of it in the same module with the node id just above its own, so
/// the files stay in (module, node) order as a real city's are.
fn added(src: &SceneSource, at: usize, like: usize) -> SceneSource {
    assert_eq!(
        at,
        like + 1,
        "a new file goes right after the one it copies"
    );
    edited(src, |c, files| {
        let node = NodeId(c.building_nodes[like].0 + 1);
        assert!(c.building_nodes.get(at).is_none_or(|n| n.0 > node.0));
        c.buildings.insert(at, c.buildings[like]);
        c.building_nodes.insert(at, node);
        files.insert(at, files[like]);
    })
}

/// The direct build of a source with the building ids the worker gave it.
fn direct_with(src: &SceneSource, ids: &Arc<BuildingIds>) -> SceneData {
    let input = SceneInput::new(&src.city, &src.files, src.unit_count);
    SceneData::build_with_ids(&input, Arc::clone(ids), LEAF)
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
    SceneData::build(&input, LEAF)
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

fn assert_arrays(model: &SceneModel, want: &BTreeMap<ArrayId, Vec<u8>>) {
    for a in model.arrays.keys().chain(want.keys()) {
        let w = want.get(a).map_or(&[][..], Vec::as_slice);
        assert!(
            model.bytes(*a) == w,
            "{a:?}: {} bytes, want {}",
            model.bytes(*a).len(),
            w.len()
        );
    }
}

/// Every building array the model holds of `shape`.
fn shape_arrays(m: &SceneModel, shape: atlas_scene::Shape) -> Vec<ArrayId> {
    m.arrays
        .keys()
        .copied()
        .filter(|a| a.kind == ArrayKind::Buildings(shape))
        .collect()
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
    assert_eq!(snap.data.tiles, data.tiles);
    assert_eq!(snap.data.chunks, data.chunks);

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
            let array = ArrayId::new(b.chunk, ArrayKind::from(b.kind));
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
    assert!(
        m.len(ArrayId::top(ArrayKind::DistrictPlates)) > 0
            && m.len(ArrayId::top(ArrayKind::ModulePlates)) > 0
    );
    assert!(shape_arrays(&m, atlas_scene::Shape::Tower).is_empty());
    let height_a = |m: &SceneModel| -> Vec<f32> {
        shape_arrays(m, atlas_scene::Shape::Tower)
            .into_iter()
            .flat_map(|a| {
                m.bytes(a)
                    .as_chunks::<BUILDING_RECORD_BYTES>()
                    .0
                    .iter()
                    .map(|r| f32::from_le_bytes(r[building::HEIGHT_A..][..4].try_into().unwrap()))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    m.apply(&batches[1]).unwrap();
    let h = height_a(&m);
    assert!(!h.is_empty() && h.iter().all(|&h| h == atlas_scene::FLAT_HEIGHT));
    m.apply(&batches[2]).unwrap();
    assert!(height_a(&m).iter().all(|&h| h == 1.0));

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
    for &a in m.arrays.keys() {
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
    for (a, bytes) in &m.arrays {
        if !matches!(a.kind, ArrayKind::Buildings(_)) {
            continue;
        }
        for r in bytes.as_chunks::<BUILDING_RECORD_BYTES>().0 {
            let id = u32::from_le_bytes(r[building::ID..][..4].try_into().unwrap());
            if id == atlas_scene::pick::word(atlas_scene::PickKind::File, file) {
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
    assert!(
        replaced
            .iter()
            .any(|a| a.kind == ArrayKind::Buildings(atlas_scene::Shape::Tower))
    );
    assert!(!replaced.contains(&ArrayId::top(ArrayKind::DistrictPlates)));
    assert!(!replaced.contains(&ArrayId::top(ArrayKind::ModulePlates)));
    assert!(
        !replaced
            .iter()
            .any(|a| a.kind == ArrayKind::Buildings(atlas_scene::Shape::Ghost))
    );
    // Only the changed file's chunk (and the blocks above it) is replaced.
    let chunks: std::collections::BTreeSet<u32> = replaced
        .iter()
        .map(|a| a.chunk)
        .filter(|&c| c != TOP_CHUNK)
        .collect();
    assert_eq!(chunks.len(), 1, "{replaced:?}");
    assert_eq!(w.last_update().rebuilt, 1);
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
            for a in shape_arrays(&m, s) {
                for r in m.bytes(a).as_chunks::<BUILDING_RECORD_BYTES>().0 {
                    if u32::from_le_bytes(r[building::ID..][..4].try_into().unwrap())
                        == atlas_scene::pick::word(atlas_scene::PickKind::File, file)
                    {
                        return u32::from_le_bytes(r[building::STRIP..][..4].try_into().unwrap());
                    }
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

fn edited(
    src: &SceneSource,
    edit: impl FnOnce(&mut City, &mut Vec<atlas_scene::FileIn>),
) -> SceneSource {
    let mut city: City = (*src.city).clone();
    let mut files = src.files.to_vec();
    edit(&mut city, &mut files);
    SceneSource {
        unit_count: src.unit_count,
        city: Arc::new(city),
        files: files.into(),
    }
}

/// Chunked updates over a city of many chunks: every kind of change
/// replays to exactly the direct build of the new input, with the lens
/// shown, and a change inside one anchor replaces only that chunk's arrays
/// and the top's.
#[test]
fn chunked_updates_replay_exactly() {
    let src = source(120_000, 16);
    let n = src.files.len();
    let lens = size_lens(n, 8);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens.clone())), 0));
    let chunks = w.data().unwrap().chunks.len();
    assert!(chunks > 4, "{chunks} chunks");
    let grid = w.data().unwrap().grid();
    let key = |s: &SceneSource, f: usize| {
        let b = s.city.buildings[f];
        grid.anchor_key(b.col, b.row)
    };
    let far = (1..n).find(|&f| key(&src, f) != key(&src, 0)).unwrap();
    let edits: Vec<(&str, SceneSource, usize)> = vec![
        ("height", with_height(&src, 5, 31.0), 1),
        (
            "shape",
            edited(&src, |_, f| f[9].shape = atlas_scene::Shape::Ghost),
            1,
        ),
        (
            "move across anchors",
            edited(&src, |c, _| {
                let to = c.buildings[far];
                c.buildings[0].col = to.col;
                c.buildings[0].row = to.row;
            }),
            2,
        ),
        (
            "module plate",
            edited(&src, |c, _| c.modules[3].rect.w += 1),
            0,
        ),
        ("file added", added(&src, 101, 100), 1),
        ("file removed", removed(&src, 50_000), 1),
        (
            "city grew",
            edited(&src, |c, _| c.extent = (c.extent.0 * 4, c.extent.1)),
            usize::MAX,
        ),
    ];
    let mut v = 2;
    let mut now = 1_000;
    for (what, new, max_rebuilt) in edits {
        // Back to the base first, then the edit.
        for next in [src.clone(), new.clone()] {
            let lens = size_lens(next.files.len(), 8);
            let b = w.handle(
                SceneMsg::Update {
                    input_version: v,
                    source: next.clone(),
                    changed: Vec::new(),
                    report: None,
                    lens: Some(lens.clone()),
                },
                now,
            );
            v += 1;
            now += 1_000;
            apply_all(&mut m, &b);
            let snap = &m.snapshot.as_ref().unwrap().data;
            let data = direct_with(&next, &snap.ids);
            let set = direct_set(&next, &data, &lens);
            assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
            assert_eq!(snap.chunks, data.chunks, "{what}");
            assert_eq!(snap.tiles, data.tiles, "{what}");
            // Back at the base, every file has its first id again.
            if next.files.len() == n {
                assert_eq!(*snap.ids, BuildingIds::identity(n), "{what}");
            }
        }
        let st = w.last_update();
        assert!(st.rebuilt as usize <= max_rebuilt, "{what}: {st:?}");
        if max_rebuilt < chunks {
            assert!(!st.full, "{what}");
        }
    }
    // A lens value of one file: one chunk's values and the top's.
    let mut h = lens.height.to_vec();
    h[777] += 1.0;
    let new_lens = LensInput {
        id: LensId::Size,
        height: h.into(),
        colour: LensColour::Height,
    };
    let b = w.handle(
        SceneMsg::Update {
            input_version: v,
            source: src.clone(),
            changed: vec![777],
            report: None,
            lens: Some(new_lens.clone()),
        },
        now,
    );
    let replaced: std::collections::BTreeSet<u32> = b[0]
        .diffs
        .iter()
        .filter_map(|d| match d {
            SceneDiff::Replace { array, .. } if array.chunk != TOP_CHUNK => Some(array.chunk),
            _ => None,
        })
        .collect();
    assert_eq!(replaced.len(), 1, "{replaced:?}");
    apply_all(&mut m, &b);
    apply_all(&mut m, &w.handle(SceneMsg::Tick, now + PULSE_MS));
    let data = direct(&src);
    let set = direct_set(&src, &data, &new_lens);
    assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
}

/// The node each building record of `data` names through its pick word,
/// checked against the file its id belongs to: same node, and the record
/// stands on that file's plot.
fn check_picks(data: &SceneData, src: &SceneSource) {
    use atlas_scene::PickKind;
    let grid = data.grid();
    for c in &data.chunks {
        let rect = grid.anchor_rect(c.key);
        for (s, recs) in c.buildings.iter().enumerate() {
            for r in recs {
                let file = data.file_of(r.id).expect("every record's id has a file") as usize;
                assert_eq!(
                    data.pick_nodes.node(PickKind::File, r.id),
                    Some(src.city.building_nodes[file]),
                    "id {} in chunk {} shape {s}",
                    r.id,
                    c.key
                );
                let b = src.city.buildings[file];
                let side = u32::from(b.bucket) + 1;
                assert_eq!(
                    r.local_xy,
                    [
                        (b.col - rect.col) as f32,
                        -((b.row + side) as f32) + rect.row as f32
                    ],
                    "id {} stands on its file's plot",
                    r.id
                );
            }
        }
    }
}

/// The id every node has in `data`.
fn ids_by_node(data: &SceneData) -> BTreeMap<NodeId, u32> {
    data.pick_nodes
        .files
        .iter()
        .enumerate()
        .filter(|(id, _)| data.file_of(*id as u32).is_some())
        .map(|(id, &n)| (n, id as u32))
        .collect()
}

/// One change of a source and its lens.
type Step = dyn Fn(&SceneSource, &LensInput) -> (SceneSource, LensInput);

/// #234: removals and additions keep every other file's building id, so
/// they rebuild one chunk each; every record still picks its own file's
/// node; freed ids are reused lowest first; and the same changes give the
/// same ids and the same diff stream.
#[test]
fn files_keep_their_ids_through_removals_and_additions() {
    let run = || {
        let src = source(120_000, 16);
        let lens = size_lens(src.files.len(), 8);
        let mut w = worker();
        let mut m = SceneModel::default();
        let mut stream = w.handle(build_msg(1, &src, Some(lens.clone())), 0);
        apply_all(&mut m, &stream);
        let chunks = w.data().unwrap().chunks.len();
        assert!(chunks > 4, "{chunks} chunks");
        let mut ids: Vec<Arc<BuildingIds>> = Vec::new();
        let mut cur = src.clone();
        let mut cur_lens = lens;
        // Remove two files far apart, add one back near the first, remove
        // the last file, add one at the end.
        let steps: Vec<(&str, Box<Step>)> = vec![
            (
                "remove 40,000",
                Box::new(|s, l| (removed(s, 40_000), with_value(l, 40_000, None))),
            ),
            (
                "remove 90,000",
                Box::new(|s, l| (removed(s, 90_000), with_value(l, 90_000, None))),
            ),
            (
                "add at 40,001",
                Box::new(|s, l| (added(s, 40_001, 40_000), with_value(l, 40_001, Some(77.0)))),
            ),
            (
                "remove the last",
                Box::new(|s, l| {
                    let last = s.files.len() - 1;
                    (removed(s, last), with_value(l, last, None))
                }),
            ),
            (
                "add at the end",
                Box::new(|s, l| {
                    let end = s.files.len();
                    (added(s, end, end - 1), with_value(l, end, Some(5.0)))
                }),
            ),
            (
                "add two in one module at once",
                Box::new(|s, l| {
                    let one = added(s, 70_002, 70_001);
                    let l = with_value(l, 70_002, Some(9.0));
                    (
                        added(&one, 70_001, 70_000),
                        with_value(&l, 70_001, Some(8.0)),
                    )
                }),
            ),
        ];
        for (v, (what, step)) in (2u64..).zip(&steps) {
            let before = m.snapshot.as_ref().unwrap().data.clone();
            let (next, next_lens) = step(&cur, &cur_lens);
            let b = w.handle(
                SceneMsg::Update {
                    input_version: v,
                    source: next.clone(),
                    changed: Vec::new(),
                    report: None,
                    lens: Some(next_lens.clone()),
                },
                v * 1_000,
            );
            apply_all(&mut m, &b);
            stream.extend(b);
            let st = w.last_update();
            assert!(!st.full && st.rebuilt <= 1, "{what}: {st:?}");
            let snap = m.snapshot.as_ref().unwrap().data.clone();
            // Exactly the direct build with the same ids, lens included.
            let data = direct_with(&next, &snap.ids);
            let set = direct_set(&next, &data, &next_lens);
            assert_arrays(&m, &encode_scene(&data, [Some(&set), Some(&set)]));
            assert_eq!(snap.chunks, data.chunks, "{what}");
            check_picks(&snap, &next);
            // Every file still there kept its id.
            let (old, new) = (ids_by_node(&before), ids_by_node(&snap));
            for (node, id) in &new {
                if let Some(was) = old.get(node) {
                    assert_eq!(was, id, "{what}: {node:?}");
                }
            }
            assert_eq!(new.len(), next.files.len(), "{what}");
            ids.push(Arc::clone(&snap.ids));
            cur = next;
            cur_lens = next_lens;
        }
        // Freed ids are reused lowest first: 40,000 (freed first) by the
        // first file added, then 90,001 (the file at 90,000 after the first
        // removal) by the file added at the end. The last file's id 119,999
        // was freed with nothing above it, so the table shrank.
        assert_eq!(ids[1].file(90_001), None);
        assert_eq!(ids[2].id(40_001), 40_000);
        let n = ids[4].files();
        assert_eq!(ids[3].id_count(), 119_999);
        assert_eq!(ids[4].id(n as u32 - 1), 90_001);
        assert_eq!(ids[4].id_count(), 119_999);
        (ids, digest(&stream))
    };
    let (a, b) = (run(), run());
    assert_eq!(a.0, b.0, "the same changes give the same ids");
    assert_eq!(a.1, b.1, "and the same diffs");
}

fn timing(buildings: u32) -> (f64, f64, f64, u64, u32, u32) {
    let src = source(buildings, 14);
    let n = buildings as usize;
    let lens = size_lens(n, 3);
    let mut w = worker();
    let t = Instant::now();
    let b = w.handle(build_msg(1, &src, Some(lens.clone())), 0);
    let build = t.elapsed();
    assert_eq!(b.len(), 4);
    let mut times = Vec::new();
    let mut bytes = 0u64;
    for i in 0..10u64 {
        let f = (i * 7_919) as usize % n;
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
        let st = w.last_update();
        assert!(!st.full);
        bytes = bytes.max(st.replaced_bytes);
    }
    times.sort();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    let st = w.last_update();
    (
        ms(build),
        ms(times[times.len() / 2]),
        ms(times[times.len() - 1]),
        bytes,
        st.chunks,
        st.rebuilt,
    )
}

/// #101 acceptance: one changed file in a 100,000-building scene produces
/// its diffs in under 150 ms. Timed, so run on demand:
/// `cargo test --release -p atlas-scene --test worker -- --ignored --nocapture`.
#[test]
#[ignore = "timing; run on demand"]
fn update_timing_100k() {
    let (build, median, max, bytes, chunks, rebuilt) = timing(100_000);
    println!(
        "100,000 buildings: full build to measured {build:.1} ms; one-file update median {median:.1} ms, max {max:.1} ms; at most {:.2} MB replaced; {rebuilt} of {chunks} chunks rebuilt",
        bytes as f64 / 1e6
    );
    assert!(max < 150.0);
}

/// #102 acceptance: one changed file in a 1,000,000-building scene, from
/// change to diffs, under 50 ms and under 4 MB uploaded. Timed, so run on
/// demand (see `update_timing_100k`).
#[test]
#[ignore = "timing; run on demand"]
fn update_timing_1m() {
    let (build, median, max, bytes, chunks, rebuilt) = timing(1_000_000);
    println!(
        "1,000,000 buildings: full build to measured {build:.1} ms; one-file update median {median:.1} ms, max {max:.1} ms; at most {:.2} MB replaced; {rebuilt} of {chunks} chunks rebuilt",
        bytes as f64 / 1e6
    );
    assert!(bytes < 4_000_000, "{bytes} bytes");
    assert!(max < 50.0, "{max} ms");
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
    assert_ne!(night, blue, "the ramps colour differently");
    assert_arrays(&m, &encode_scene(&data, [Some(&night), Some(&blue)]));
}

/// A size lens with a value inserted at `at` (`Some`) or the value at `at`
/// removed (`None`): the lens of a file added or removed there.
fn with_value(lens: &LensInput, at: usize, v: Option<f32>) -> LensInput {
    let mut h = lens.height.to_vec();
    match v {
        Some(v) => h.insert(at, v),
        None => {
            h.remove(at);
        }
    }
    LensInput {
        id: lens.id,
        height: h.into(),
        colour: LensColour::Height,
    }
}

/// Update time and bytes written for four kinds of change at `n` buildings:
/// one file's height, one lens value (percentile kept), one file added and
/// one file removed in the middle, with their lens values. Each from the
/// same base.
fn cases(n: u32) {
    let src = source(n, 21);
    let lens = size_lens(n as usize, 3);
    let base = || {
        let mut w = worker();
        w.handle(build_msg(1, &src, Some(lens.clone())), 0);
        w
    };
    let mid = n as usize / 2;
    let mut l = lens.height.to_vec();
    l[mid] = (l[mid] * 0.5).max(1.0);
    let edits: Vec<(&str, SceneSource, LensInput)> = vec![
        ("edit one file", with_height(&src, mid, 7.0), lens.clone()),
        (
            "lens value",
            src.clone(),
            LensInput {
                id: LensId::Size,
                height: l.into(),
                colour: LensColour::Height,
            },
        ),
        (
            "add one file",
            added(&src, mid + 1, mid),
            with_value(&lens, mid + 1, Some(123.0)),
        ),
        (
            "remove one file",
            removed(&src, mid),
            with_value(&lens, mid, None),
        ),
    ];
    for (what, new, l) in edits {
        let mut times = Vec::new();
        let mut st = None;
        for _ in 0..5 {
            let mut w = base();
            let t = Instant::now();
            w.handle(
                SceneMsg::Update {
                    input_version: 2,
                    source: new.clone(),
                    changed: vec![mid as u32],
                    report: None,
                    lens: Some(l.clone()),
                },
                1_000,
            );
            times.push(t.elapsed().as_secs_f64() * 1e3);
            st = Some(w.last_update());
        }
        times.sort_by(f64::total_cmp);
        let st = st.unwrap();
        println!(
            "{n} buildings, {what}: median {:.1} ms, max {:.1} ms, {:.2} MB written, {} of {} chunks rebuilt, full {}",
            times[2],
            times[4],
            st.replaced_bytes as f64 / 1e6,
            st.rebuilt,
            st.chunks,
            st.full
        );
        if what.ends_with("one file") {
            // #234: an added or removed file rebuilds only its chunk.
            assert!(!st.full && st.rebuilt <= 1, "{what}: {st:?}");
            assert!(st.replaced_bytes < 4_000_000, "{what}: {st:?}");
        }
    }
}

/// `cargo test --release -p atlas-scene --test worker update_cases -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "timing; run on demand"]
fn update_cases_100k_and_1m() {
    cases(100_000);
    cases(1_000_000);
}

/// Arrays (GPU buffers) and bytes a consumer holds after a full build.
#[test]
#[ignore = "measurement; run on demand"]
fn arrays_held_at_a_million() {
    let src = source(1_000_000, 21);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(
        &mut m,
        &w.handle(build_msg(1, &src, Some(size_lens(1_000_000, 3))), 0),
    );
    let bytes: usize = m.arrays.values().map(Vec::len).sum();
    println!(
        "1,000,000 buildings: {} arrays held, {:.1} MB",
        m.arrays.len(),
        bytes as f64 / 1e6
    );
}

/// Review of #102: a new build of a smaller city (no tiles above the anchor
/// depth) frees the top block arrays the earlier build left in the
/// consumer.
#[test]
fn a_new_build_frees_top_arrays_it_no_longer_has() {
    let big = source(120_000, 22);
    let small = source(3_000, 23);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &big, None), 0));
    assert!(m.len(ArrayId::top(ArrayKind::ModuleBlocks)) > 0);
    apply_all(&mut m, &w.handle(build_msg(2, &small, None), 10));
    assert_eq!(m.len(ArrayId::top(ArrayKind::ModuleBlocks)), 0);
    assert_arrays(&m, &encode_scene(&direct(&small), [None, None]));
}
