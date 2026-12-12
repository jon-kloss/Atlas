//! Labels (#111): the cap and no overlap over the scripted path on the
//! 1,000,000-building city, slot stability, a deterministic placement hash,
//! the classes of each level, the budget cut-off, fades and persistence by
//! node id.

mod common;

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};

use atlas_scene::{
    Budget, Caps, DEFAULT_FRAMES, Floor, Focus, LabelFace, LabelFrame, LabelKind, LabelParams,
    LabelSlot, LabelSource, LabelTarget, Labeler, LodParams, PlacedLabel, SceneData, Selection,
    Shape, SyntheticLabels, TextMeasure, ZoomLevel, ZoomState, opening_level, poses, probe, select,
    select_faded,
};
use common::{Cam, build, million};
use glam::dcamera::rh::{proj::directx as proj64, view as view64};
use glam::{DVec2, DVec3};

/// Fixed advances: enough to give real widths without the renderer.
struct Measure;

impl TextMeasure for Measure {
    fn width(&self, face: LabelFace, text: &str, size_px: f32) -> f32 {
        let em = match face {
            LabelFace::Sans => 0.55,
            LabelFace::Mono => 0.6,
        };
        text.chars().count() as f32 * em * size_px
    }

    fn extent(&self, _face: LabelFace) -> [f32; 2] {
        [0.95, 0.25]
    }
}

/// The view-projection matrix `Cam::view` builds, column-major.
fn matrix(c: &Cam) -> [[f64; 4]; 4] {
    let h = DVec3::new(c.heading.sin(), c.heading.cos(), 0.0);
    let (st, ct) = c.tilt.sin_cos();
    let forward = h * st - DVec3::Z * ct;
    let up = h * ct + DVec3::Z * st;
    let eye = c.target.extend(0.0) - forward * c.distance;
    let near = (c.distance * 0.01).max(0.05);
    (proj64::perspective_infinite_reverse(c.fov_y, c.viewport.x / c.viewport.y, near)
        * view64::look_to_mat4(eye, forward, up))
    .to_cols_array_2d()
}

fn own_height(scene: &SceneData) -> impl Fn(u32, Shape, u32) -> f32 + '_ {
    |c, s, i| scene.buildings(scene.chunk_index(c).unwrap() as u32, s)[i as usize].height
}

fn ms(i: usize) -> f64 {
    i as f64 * 1000.0 / 60.0
}

/// One labelled frame.
struct Shot {
    level: ZoomLevel,
    labels: Vec<PlacedLabel>,
}

/// Places labels for one camera at a given level.
fn shot(
    labeler: &mut Labeler,
    scene: &SceneData,
    cam: &Cam,
    sel: &Selection,
    level: ZoomLevel,
    now_ms: f64,
    budget: Budget<'_>,
) -> Shot {
    let height = own_height(scene);
    let view = cam.view();
    let frame = LabelFrame {
        scene,
        view: &view,
        view_proj: matrix(cam),
        selection: sel,
        level,
        height: &height,
        focus: Focus::default(),
        now_ms,
        version: 1,
        floors: None,
    };
    let labels = labeler
        .place(&frame, &SyntheticLabels, &Measure, budget)
        .to_vec();
    Shot { level, labels }
}

/// Flies the scripted path with the zoom level as the map keeps it, and
/// labels each frame.
fn fly(scene: &SceneData, extent: (u32, u32), budget: Budget<'_>) -> Vec<Shot> {
    let lod = LodParams::default();
    let mut prev: Option<Selection> = None;
    let mut zoom = ZoomState::new(opening_level(scene.building_count()));
    let mut labeler = Labeler::new(LabelParams::default());
    let mut out = Vec::new();
    for (i, p) in poses(extent, DEFAULT_FRAMES).into_iter().enumerate() {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = cam.view();
        let sel = select(scene, &view, Caps::default(), &lod, prev.as_ref());
        let level = zoom.level();
        out.push(shot(&mut labeler, scene, &cam, &sel, level, ms(i), budget));
        let pr = probe(scene, &view, &sel, own_height(scene));
        zoom.update(&pr, ms(i), lod.min_dwell_ms);
        prev = Some(sel);
    }
    out
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn check_frame(s: &Shot, viewport: [f32; 2], what: &str) {
    assert!(s.labels.len() <= 60, "{what}: {} labels", s.labels.len());
    for (i, a) in s.labels.iter().enumerate() {
        let r = a.rect;
        assert!(
            r[0] >= 0.0 && r[1] >= 0.0 && r[2] <= viewport[0] && r[3] <= viewport[1],
            "{what}: {:?} off screen {r:?}",
            a.key
        );
        assert!(
            a.key.kind.shown_at(s.level),
            "{what}: {:?} at {}",
            a.key.kind,
            s.level
        );
        assert!((0.0..=1.0).contains(&a.alpha), "{what}: alpha {}", a.alpha);
        for b in &s.labels[i + 1..] {
            assert!(
                !overlaps(a.rect, b.rect),
                "{what}: {:?} {:?} overlaps {:?} {:?}",
                a.key,
                a.rect,
                b.key,
                b.rect
            );
            assert_ne!(a.key, b.key, "{what}: placed twice");
        }
    }
}

fn hash(shots: &[Shot]) -> u64 {
    let mut h = DefaultHasher::new();
    for (i, s) in shots.iter().enumerate() {
        i.hash(&mut h);
        for l in &s.labels {
            l.key.hash(&mut h);
            l.slot.hash(&mut h);
            l.text.hash(&mut h);
            l.rect.map(f32::to_bits).hash(&mut h);
            l.alpha.to_bits().hash(&mut h);
        }
    }
    h.finish()
}

/// Share of labels shown in two consecutive frames (and not fading out in
/// either) that kept their slot.
fn kept_share(shots: &[Shot]) -> (u64, u64) {
    let (mut same, mut both) = (0u64, 0u64);
    for w in shots.windows(2) {
        for a in &w[1].labels {
            if let Some(b) = w[0].labels.iter().find(|b| b.key == a.key) {
                both += 1;
                if a.slot == b.slot {
                    same += 1;
                }
            }
        }
    }
    (same, both)
}

#[test]
fn scripted_path_caps_labels_never_overlaps_and_keeps_slots() {
    let city = million();
    let vp = [2560.0, 1440.0];
    let shots = fly(&city.scene, city.extent, Budget::Steps(u32::MAX));
    let mut per_level = [0usize; 5];
    let mut frames_per_level = [0usize; 5];
    for (i, s) in shots.iter().enumerate() {
        check_frame(s, vp, &format!("frame {i}"));
        per_level[s.level.number() as usize - 1] += s.labels.len();
        frames_per_level[s.level.number() as usize - 1] += 1;
    }
    let (same, both) = kept_share(&shots);
    let share = same as f64 / both.max(1) as f64;
    eprintln!(
        "labels per level {per_level:?} over frames {frames_per_level:?}; \
         kept slot {same} of {both} ({:.2}%)",
        share * 100.0
    );
    // Every level the path reaches has labels.
    for (n, (&l, &f)) in per_level.iter().zip(&frames_per_level).enumerate() {
        if f > 0 {
            assert!(l > 0, "no labels at level {}", n + 1);
        }
    }
    assert!(share >= 0.95, "slot kept in {:.2}%", share * 100.0);
}

#[test]
fn placement_is_deterministic_in_step_mode() {
    let built = build(100_000, 5);
    let a = fly(&built.scene, built.extent, Budget::Steps(200));
    let b = fly(&built.scene, built.extent, Budget::Steps(200));
    let (ha, hb) = (hash(&a), hash(&b));
    eprintln!("placement hash {ha:#018x}");
    assert_eq!(ha, hb);
    assert!(a.iter().any(|s| !s.labels.is_empty()));
}

/// #234: building records carry stable ids, not file indices. A scene
/// whose ids went through a removal and an addition places exactly the
/// labels (keys, files, text, rectangles) of a fresh build of the same
/// files: labels still name files by index.
#[test]
fn labels_name_the_same_files_whatever_the_building_ids() {
    use std::sync::Arc;

    use atlas_scene::ids::FREE;
    use atlas_scene::{BuildingIds, SceneInput, synthetic_input, synthetic_unit_count};
    let city = atlas_layout::generate(&atlas_layout::SyntheticParams {
        buildings: 30_000,
        seed: 5,
        ..atlas_layout::SyntheticParams::default()
    });
    let files = synthetic_input(&city, 5);
    // File 10 removed, then a copy of file 20,000 added next to it.
    let mut less = city.clone();
    let mut less_files = files.clone();
    less.buildings.remove(10);
    less_files.remove(10);
    less.buildings.insert(20_000, city.buildings[20_000]);
    less_files.insert(20_000, files[20_000]);
    let n = less.buildings.len() as u32;
    let gone: Vec<u32> = (0..n - 1).map(|j| if j < 10 { j } else { j + 1 }).collect();
    let ids = BuildingIds::identity(30_000).follow(&gone);
    let mut back: Vec<u32> = (0..n - 1).collect();
    back.insert(20_000, FREE);
    let ids = ids.follow(&back);
    assert!(!ids.is_identity());
    let input = SceneInput::new(&less, &less_files, synthetic_unit_count(&less));
    let fresh = SceneData::build(&input, 64);
    let followed = SceneData::build_with_ids(&input, Arc::new(ids), 64);
    assert_ne!(fresh.chunks, followed.chunks, "the ids differ");
    let a = fly(&fresh, less.extent, Budget::Steps(u32::MAX));
    let b = fly(&followed, less.extent, Budget::Steps(u32::MAX));
    let files = |s: &[Shot]| {
        s.iter()
            .flat_map(|s| &s.labels)
            .filter(|l| l.key.kind == LabelKind::File)
            .count()
    };
    assert!(files(&a) > 0, "the path shows file labels");
    for (x, y) in a.iter().zip(&b) {
        let t = |s: &Shot| {
            s.labels
                .iter()
                .map(|l| (l.key, l.text.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(t(x), t(y));
    }
    assert_eq!(hash(&a), hash(&b));
}

/// A one-pixel move of the camera changes no label's slot.
#[test]
fn one_pixel_moves_keep_every_slot() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let path = poses(city.extent, DEFAULT_FRAMES);
    let mut checked = 0;
    for level in ZoomLevel::ALL {
        for i in (0..path.len()).step_by(97) {
            let p = path[i];
            let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
            let view = cam.view();
            let sel = select(scene, &view, Caps::default(), &lod, None);
            let mut labeler = Labeler::new(LabelParams {
                fade_ms: 0.0,
                ..LabelParams::default()
            });
            let a = shot(
                &mut labeler,
                scene,
                &cam,
                &sel,
                level,
                0.0,
                Budget::Steps(u32::MAX),
            );
            // One pixel at the target's distance, sideways on screen.
            let px = view.px_per_cell(p.distance);
            let side = DVec2::new(p.heading.cos(), -p.heading.sin());
            let moved = Cam::new(cam.target + side / px, p.distance, p.heading, p.tilt);
            let mview = moved.view();
            let msel = select(scene, &mview, Caps::default(), &lod, Some(&sel));
            let b = shot(
                &mut labeler,
                scene,
                &moved,
                &msel,
                level,
                16.0,
                Budget::Steps(u32::MAX),
            );
            for l in &b.labels {
                if let Some(o) = a.labels.iter().find(|o| o.key == l.key) {
                    assert_eq!(l.slot, o.slot, "{level} frame {i}: {:?}", l.key);
                    checked += 1;
                }
            }
        }
    }
    eprintln!("{checked} labels kept their slot");
    assert!(checked > 100);
}

/// Each level labels only its own classes, and the coarse levels name
/// plates.
#[test]
fn each_level_shows_only_its_classes() {
    let built = build(40_000, 3);
    let scene = &built.scene;
    let lod = LodParams::default();
    let mut seen = [[false; 8]; 5];
    for p in poses(built.extent, DEFAULT_FRAMES).into_iter().step_by(40) {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = cam.view();
        let sel = select(scene, &view, Caps::default(), &lod, None);
        for level in ZoomLevel::ALL {
            let mut labeler = Labeler::new(LabelParams::default());
            let s = shot(
                &mut labeler,
                scene,
                &cam,
                &sel,
                level,
                0.0,
                Budget::Steps(u32::MAX),
            );
            check_frame(&s, [2560.0, 1440.0], &format!("{level}"));
            for l in &s.labels {
                seen[level.number() as usize - 1][l.key.kind as usize] = true;
            }
        }
    }
    use LabelKind as K;
    let has = |z: ZoomLevel, k: K| seen[z.number() as usize - 1][k as usize];
    assert!(has(ZoomLevel::Systems, K::District));
    assert!(has(ZoomLevel::Modules, K::Module));
    assert!(has(ZoomLevel::Files, K::File));
    assert!(
        has(ZoomLevel::Files, K::Badge),
        "the synthetic mix has badges"
    );
    assert!(has(ZoomLevel::Symbols, K::Symbol));
    assert!(has(ZoomLevel::Code, K::Signature) && has(ZoomLevel::Code, K::LineNumber));
}

/// A street-level camera over the middle of a city, looking down.
fn street(extent: (u32, u32), distance: f64) -> Cam {
    let c = common::centre(extent);
    Cam::new(c, distance, 0.3, 0.6)
}

/// A slow clock: the budget cuts placement off and the frame still has
/// labels.
#[test]
fn a_slow_frame_is_cut_off_and_still_has_labels() {
    let built = build(100_000, 7);
    let scene = &built.scene;
    let cam = street(built.extent, 120.0);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let mut labeler = Labeler::new(LabelParams::default());
    let t = Cell::new(0u64);
    let now_us = || {
        t.set(t.get() + 100);
        t.get()
    };
    let budget = Budget::Clock {
        now_us: &now_us,
        limit_us: 500,
    };
    let s = shot(
        &mut labeler,
        scene,
        &cam,
        &sel,
        ZoomLevel::Files,
        0.0,
        budget,
    );
    let st = labeler.stats();
    eprintln!("{st:?}");
    assert!(st.cut_off);
    assert!(!s.labels.is_empty());
    assert!(st.tried < 20, "{st:?}");
    // A fast clock places to the cap or until candidates run out.
    let mut labeler = Labeler::new(LabelParams::default());
    let zero = || 0u64;
    let s = shot(
        &mut labeler,
        scene,
        &cam,
        &sel,
        ZoomLevel::Files,
        0.0,
        Budget::Clock {
            now_us: &zero,
            limit_us: 500,
        },
    );
    assert!(!labeler.stats().cut_off);
    assert!(s.labels.len() > 20, "{}", s.labels.len());
}

/// Labels fade in over 100 ms, fade out when they leave, and snap with no
/// fade.
#[test]
fn labels_fade_in_and_out() {
    let built = build(40_000, 2);
    let scene = &built.scene;
    let cam = street(built.extent, 150.0);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let mut labeler = Labeler::new(LabelParams::default());
    let run =
        |l: &mut Labeler, level, t| shot(l, scene, &cam, &sel, level, t, Budget::Steps(u32::MAX));
    let a = run(&mut labeler, ZoomLevel::Files, 0.0);
    assert!(!a.labels.is_empty());
    assert!(a.labels.iter().all(|l| l.alpha == 0.0));
    assert_eq!(labeler.stats().fading_until, Some(100.0));
    let b = run(&mut labeler, ZoomLevel::Files, 50.0);
    assert!(b.labels.iter().all(|l| (l.alpha - 0.5).abs() < 1e-6));
    let c = run(&mut labeler, ZoomLevel::Files, 120.0);
    assert!(c.labels.iter().all(|l| l.alpha == 1.0));
    assert_eq!(labeler.stats().fading_until, None);
    assert_eq!(
        a.labels.iter().map(|l| (l.key, l.slot)).collect::<Vec<_>>(),
        c.labels.iter().map(|l| (l.key, l.slot)).collect::<Vec<_>>()
    );
    // A level change: the file labels are not candidates any more and go.
    let d = run(&mut labeler, ZoomLevel::Modules, 130.0);
    assert!(d.labels.iter().all(|l| l.key.kind == LabelKind::Module));

    // No fade (reduced motion): shown at once.
    let mut labeler = Labeler::new(LabelParams {
        fade_ms: 0.0,
        ..LabelParams::default()
    });
    let f = run(&mut labeler, ZoomLevel::Files, 0.0);
    assert!(f.labels.iter().all(|l| l.alpha == 1.0));
    assert_eq!(labeler.stats().fading_until, None);
}

/// Labels not placed this frame (here: the step budget stops after five)
/// fade out at their slot, inside the cap and without overlap; the
/// selected file goes first.
#[test]
fn labels_left_out_fade_out_in_place() {
    let built = build(40_000, 2);
    let scene = &built.scene;
    let cam = street(built.extent, 150.0);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let height = own_height(scene);
    let mut labeler = Labeler::new(LabelParams::default());
    let mut frame = LabelFrame {
        scene,
        view: &view,
        view_proj: matrix(&cam),
        selection: &sel,
        level: ZoomLevel::Files,
        height: &height,
        focus: Focus::default(),
        now_ms: 0.0,
        version: 1,
        floors: None,
    };
    labeler.place(&frame, &SyntheticLabels, &Measure, Budget::Steps(u32::MAX));
    frame.now_ms = 200.0;
    let first = labeler
        .place(&frame, &SyntheticLabels, &Measure, Budget::Steps(u32::MAX))
        .to_vec();
    assert!(first.len() > 10 && first.iter().all(|l| l.alpha == 1.0));
    frame.now_ms = 225.0;
    let second = labeler
        .place(&frame, &SyntheticLabels, &Measure, Budget::Steps(5))
        .to_vec();
    let st = labeler.stats();
    assert_eq!(st.placed, 5);
    assert_eq!(st.fading_out as usize, first.len() - 5);
    for l in &second[5..] {
        let before = first.iter().find(|f| f.key == l.key).expect("was shown");
        assert_eq!((before.slot, before.rect), (l.slot, l.rect));
        assert_eq!(l.alpha, 1.0, "the fade starts now");
    }
    check_frame(
        &Shot {
            level: ZoomLevel::Files,
            labels: second,
        },
        [2560.0, 1440.0],
        "fading",
    );
    assert_eq!(labeler.stats().fading_until, Some(325.0));
    frame.now_ms = 250.0;
    let third = labeler
        .place(&frame, &SyntheticLabels, &Measure, Budget::Steps(5))
        .to_vec();
    assert_eq!(third.len(), first.len());
    assert!(third[5..].iter().all(|l| (l.alpha - 0.75).abs() < 1e-6));
    // Gone once faded.
    frame.now_ms = 400.0;
    labeler.place(&frame, &SyntheticLabels, &Measure, Budget::Steps(5));
    assert_eq!(labeler.labels().len(), 5);

    // The selected file goes first, whatever its size.
    let last = first.last().unwrap().key;
    frame.focus.selected = Some(last.id);
    labeler.place(&frame, &SyntheticLabels, &Measure, Budget::Steps(u32::MAX));
    assert_eq!(labeler.labels()[0].key, last);
}

/// Persistence follows the source's ids, not array indices: the same
/// labels under a source that renames every id are new labels.
#[test]
fn persistence_is_keyed_by_node_id() {
    struct Shifted(u64);
    impl LabelSource for Shifted {
        fn id(&self, kind: LabelKind, index: u32) -> u64 {
            SyntheticLabels.id(kind, index) + self.0
        }
        fn text(&self, t: LabelTarget, out: &mut String) {
            SyntheticLabels.text(t, out);
        }
        fn floors(&self, file: u32, out: &mut Vec<Floor>) {
            SyntheticLabels.floors(file, out);
        }
    }
    let built = build(40_000, 2);
    let scene = &built.scene;
    let cam = street(built.extent, 150.0);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let height = own_height(scene);
    let mut frame = LabelFrame {
        scene,
        view: &view,
        view_proj: matrix(&cam),
        selection: &sel,
        level: ZoomLevel::Files,
        height: &height,
        focus: Focus::default(),
        now_ms: 0.0,
        version: 1,
        floors: None,
    };
    let mut labeler = Labeler::new(LabelParams::default());
    labeler.place(&frame, &Shifted(0), &Measure, Budget::Steps(u32::MAX));
    frame.now_ms = 300.0;
    let same = labeler
        .place(&frame, &Shifted(0), &Measure, Budget::Steps(u32::MAX))
        .to_vec();
    assert!(same.iter().all(|l| l.alpha == 1.0));
    frame.now_ms = 310.0;
    let renamed = labeler
        .place(&frame, &Shifted(1 << 40), &Measure, Budget::Steps(u32::MAX))
        .to_vec();
    assert!(
        renamed
            .iter()
            .filter(|l| l.key.id >= 1 << 40)
            .all(|l| l.alpha < 1.0),
        "new ids fade in"
    );
}

/// A region city names regions and districts at Systems.
#[test]
fn systems_names_regions_and_districts() {
    let built = build(200_000, 11);
    let scene = &built.scene;
    let size = f64::from(built.extent.0.max(built.extent.1));
    let cam = Cam::new(common::centre(built.extent), size * 1.1, 0.0, 0.2);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let mut labeler = Labeler::new(LabelParams::default());
    let s = shot(
        &mut labeler,
        scene,
        &cam,
        &sel,
        ZoomLevel::Systems,
        0.0,
        Budget::Steps(u32::MAX),
    );
    check_frame(&s, [2560.0, 1440.0], "systems");
    assert!(s.labels.iter().any(|l| l.key.kind == LabelKind::District));
    if !scene.region_plates.is_empty() {
        assert!(s.labels.iter().any(|l| l.key.kind == LabelKind::Region));
    }
    // Area labels sit centred on their plates when there is room.
    assert!(s.labels.iter().any(|l| l.slot == LabelSlot::Centre));
}

/// With the map's drawn floors given, floor labels sit on those bands
/// (by building, not by the source), and gap bands get no label.
#[test]
fn floor_labels_follow_the_drawn_floors() {
    let built = build(40_000, 2);
    let scene = &built.scene;
    let cam = street(built.extent, 25.0);
    let view = cam.view();
    let sel = select(scene, &view, Caps::default(), &LodParams::default(), None);
    let height = own_height(scene);
    // Three bands per building, the middle one a gap.
    let drawn = |_: u32, _: Shape, _: u32, out: &mut Vec<Floor>| {
        out.extend([
            Floor {
                top: 0.0,
                bottom: 0.3,
                gap: false,
            },
            Floor {
                top: 0.3,
                bottom: 0.4,
                gap: true,
            },
            Floor {
                top: 0.4,
                bottom: 1.0,
                gap: false,
            },
        ]);
    };
    for level in [ZoomLevel::Symbols, ZoomLevel::Code] {
        let frame = LabelFrame {
            scene,
            view: &view,
            view_proj: matrix(&cam),
            selection: &sel,
            level,
            height: &height,
            focus: Focus::default(),
            now_ms: 0.0,
            version: 1,
            floors: Some(&drawn),
        };
        let mut labeler = Labeler::new(LabelParams::default());
        let labels = labeler
            .place(&frame, &SyntheticLabels, &Measure, Budget::Steps(u32::MAX))
            .to_vec();
        let floors: Vec<u32> = labels
            .iter()
            .filter(|l| l.key.kind != LabelKind::Badge)
            .map(|l| l.key.floor)
            .collect();
        assert!(!floors.is_empty(), "{level}: no floor labels");
        assert!(
            floors.iter().all(|&f| f == 0 || f == 2),
            "{level}: {floors:?}"
        );
    }
}

/// During a cross-fade (#112) labels follow the incoming form: placing them
/// with a fading selection gives exactly the labels of the target cut.
#[test]
fn labels_follow_the_incoming_form_during_a_fade() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let mut prev: Option<Selection> = None;
    let mut zoom = ZoomState::new(opening_level(scene.building_count()));
    let (mut a, mut b) = (
        Labeler::new(LabelParams::default()),
        Labeler::new(LabelParams::default()),
    );
    let mut fading_frames = 0;
    for (i, p) in poses(city.extent, DEFAULT_FRAMES).into_iter().enumerate() {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = cam.view();
        let faded = select_faded(scene, &view, Caps::default(), &lod, prev.as_ref(), ms(i));
        let level = zoom.level();
        let with_fades = shot(
            &mut a,
            scene,
            &cam,
            &faded,
            level,
            ms(i),
            Budget::Steps(u32::MAX),
        );
        check_frame(&with_fades, [2560.0, 1440.0], &format!("frame {i}"));
        if !faded.fades.is_empty() {
            fading_frames += 1;
            // The same target without its outgoing forms.
            let mut target = faded.clone();
            target.fades.clear();
            let plain = shot(
                &mut b,
                scene,
                &cam,
                &target,
                level,
                ms(i),
                Budget::Steps(u32::MAX),
            );
            assert_eq!(
                with_fades
                    .labels
                    .iter()
                    .map(|l| (l.key, l.slot))
                    .collect::<Vec<_>>(),
                plain
                    .labels
                    .iter()
                    .map(|l| (l.key, l.slot))
                    .collect::<Vec<_>>(),
                "frame {i}"
            );
        } else {
            shot(
                &mut b,
                scene,
                &cam,
                &faded,
                level,
                ms(i),
                Budget::Steps(u32::MAX),
            );
        }
        let pr = probe(scene, &view, &faded, own_height(scene));
        zoom.update(&pr, ms(i), lod.min_dwell_ms);
        prev = Some(faded);
    }
    eprintln!("{fading_frames} frames with cross-fades");
    assert!(fading_frames > 0);
}
