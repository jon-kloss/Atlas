//! Landmarks and hubs (#557): the ten landmarks keep their labels at every
//! zoom level inside the 60-label cap, a hub carries its mark, and a
//! landmark has one label, not two.

mod common;

use atlas_layout::{SyntheticParams, generate};
use atlas_scene::{
    Budget, BuildingFlags, Caps, Focus, LABEL_PRIORITY, LabelFace, LabelFrame, LabelKind,
    LabelParams, Labeler, LodParams, PlacedLabel, SceneData, SceneInput, Selection, Shape,
    SyntheticLabels, TextMeasure, ZoomLevel, select, synthetic_input, synthetic_unit_count,
};
use common::{Cam, LEAF_CELLS};
use glam::dcamera::rh::{proj::directx as proj64, view as view64};
use glam::{DVec2, DVec3};

struct Measure;

impl TextMeasure for Measure {
    fn width(&self, _face: LabelFace, text: &str, size_px: f32) -> f32 {
        text.chars().count() as f32 * 0.55 * size_px
    }

    fn extent(&self, _face: LabelFace) -> [f32; 2] {
        [0.95, 0.25]
    }
}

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

struct World {
    scene: SceneData,
    extent: (u32, u32),
    landmarks: Vec<u32>,
    hubs: Vec<u32>,
}

/// A 20,000-file city with ten landmarks and three hubs spread through it.
fn world() -> World {
    let city = generate(&SyntheticParams {
        buildings: 20_000,
        seed: 7,
        ..SyntheticParams::default()
    });
    let mut files = synthetic_input(&city, 7);
    let n = files.len() as u32;
    let landmarks: Vec<u32> = (0..10).map(|i| 500 + i * (n - 1000) / 10).collect();
    let hubs: Vec<u32> = (0..3).map(|i| 1300 + i * (n - 2000) / 3).collect();
    for &f in &landmarks {
        files[f as usize].flags |= BuildingFlags::LANDMARK;
        files[f as usize].shape = Shape::Tower;
    }
    for &f in &hubs {
        files[f as usize].flags |= BuildingFlags::HUB;
    }
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        LEAF_CELLS,
    );
    World {
        scene,
        extent: city.extent,
        landmarks,
        hubs,
    }
}

/// The same city with its ten landmarks and three hubs crowded together,
/// as a real repository's often are: the ten tallest files of one district,
/// and three more files of it as hubs (#604).
fn crowded_world() -> World {
    crowded_world_marked(true)
}

/// [`crowded_world`], with the flags set only when `marked`: the same city
/// with no landmarks or hubs, to count the names they crowd out.
fn crowded_world_marked(marked: bool) -> World {
    let city = generate(&SyntheticParams {
        buildings: 20_000,
        seed: 7,
        ..SyntheticParams::default()
    });
    let mut files = synthetic_input(&city, 7);
    let district = |f: usize| city.modules[city.buildings[f].module as usize].parent;
    let d = district(500);
    let mut members: Vec<u32> = (0..files.len() as u32)
        .filter(|&f| district(f as usize) == d)
        .collect();
    members.sort_by(|&a, &b| {
        let h = |f: u32| city.buildings[f as usize].height;
        h(b).total_cmp(&h(a)).then(a.cmp(&b))
    });
    assert!(members.len() >= 13, "district too small");
    let landmarks: Vec<u32> = members[..10].to_vec();
    let hubs: Vec<u32> = members[10..13].to_vec();
    for &f in &landmarks {
        files[f as usize].shape = Shape::Tower;
        if marked {
            files[f as usize].flags |= BuildingFlags::LANDMARK;
        }
    }
    for &f in &hubs {
        if marked {
            files[f as usize].flags |= BuildingFlags::HUB;
        }
    }
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        LEAF_CELLS,
    );
    let mut landmarks = landmarks;
    landmarks.sort_unstable();
    let mut hubs = hubs;
    hubs.sort_unstable();
    World {
        scene,
        extent: city.extent,
        landmarks,
        hubs,
    }
}

fn place(w: &World, cam: &Cam, level: ZoomLevel) -> Vec<PlacedLabel> {
    place_at(w, cam, level, 1.0)
}

fn place_at(w: &World, cam: &Cam, level: ZoomLevel, scale: f32) -> Vec<PlacedLabel> {
    let view = cam.view();
    let sel: Selection = select(
        &w.scene,
        &view,
        Caps::default(),
        &LodParams::default(),
        None,
    );
    let height = |c: u32, s: Shape, i: u32| {
        w.scene.buildings(w.scene.chunk_index(c).unwrap() as u32, s)[i as usize].height
    };
    let frame = LabelFrame {
        scene: &w.scene,
        view: &view,
        view_proj: matrix(cam),
        selection: &sel,
        level,
        height: &height,
        focus: Focus::default(),
        now_ms: 0.0,
        version: 1,
        floors: None,
    };
    let mut labeler = Labeler::new(LabelParams {
        scale,
        ..LabelParams::default()
    });
    labeler
        .place(&frame, &SyntheticLabels, &Measure, Budget::Steps(u32::MAX))
        .to_vec()
}

fn whole_city(w: &World) -> Cam {
    let (cx, cy) = (f64::from(w.extent.0) * 0.5, -f64::from(w.extent.1) * 0.5);
    Cam::new(
        DVec2::new(cx, cy),
        f64::from(w.extent.0.max(w.extent.1)) * 1.2,
        0.0,
        0.0,
    )
}

fn ids(labels: &[PlacedLabel], kind: LabelKind) -> Vec<u64> {
    let mut v: Vec<u64> = labels
        .iter()
        .filter(|l| l.key.kind == kind)
        .map(|l| l.key.id)
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn landmarks_and_hubs_are_labelled_at_systems_and_modules_inside_the_cap() {
    let w = world();
    let cam = whole_city(&w);
    for level in [ZoomLevel::Systems, ZoomLevel::Modules] {
        let labels = place(&w, &cam, level);
        assert!(labels.len() <= 60, "{level}: {} labels", labels.len());
        let want: Vec<u64> = w.landmarks.iter().map(|&f| u64::from(f)).collect();
        assert_eq!(ids(&labels, LabelKind::Landmark), want, "{level}");
        let hubs: Vec<u64> = w.hubs.iter().map(|&f| u64::from(f)).collect();
        assert_eq!(ids(&labels, LabelKind::Hub), hubs, "{level}");
        assert!(
            labels
                .iter()
                .filter(|l| l.key.kind == LabelKind::Hub)
                .all(|l| l.text == "hub")
        );
        // A landmark is named like its file.
        let named = labels
            .iter()
            .find(|l| l.key.kind == LabelKind::Landmark)
            .unwrap();
        assert!(
            !named.text.is_empty() && named.text.ends_with(".rs"),
            "{}",
            named.text
        );
    }
}

#[test]
fn a_landmark_in_view_keeps_its_label_at_every_level_with_one_label() {
    let w = world();
    let (f, centre) = {
        let s = w
            .scene
            .spots
            .iter()
            .find(|s| s.file == w.landmarks[3])
            .unwrap();
        (s.file, s.centre)
    };
    for (level, distance, tilt) in [
        (ZoomLevel::Files, 120.0, 0.9),
        (ZoomLevel::Symbols, 90.0, 0.9),
        (ZoomLevel::Code, 70.0, 0.9),
    ] {
        let cam = Cam::new(DVec2::from(centre), distance, 0.3, tilt);
        let labels = place(&w, &cam, level);
        assert!(labels.len() <= 60);
        assert!(
            ids(&labels, LabelKind::Landmark).contains(&u64::from(f)),
            "{level}: landmark label missing"
        );
        assert!(
            !labels
                .iter()
                .any(|l| l.key.kind == LabelKind::File && l.key.id == u64::from(f)),
            "{level}: the landmark has a second, file label"
        );
    }
}

#[test]
fn files_without_flags_have_no_spots() {
    let city = generate(&SyntheticParams {
        buildings: 2_000,
        seed: 3,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, 3);
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        LEAF_CELLS,
    );
    assert!(scene.spots.is_empty());
}

/// Labels never overlap: each pair of boxes is disjoint.
fn assert_no_overlap(labels: &[PlacedLabel], what: &str) {
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            let (r, o) = (a.rect, b.rect);
            assert!(
                !(r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3]),
                "{what}: {:?} {:?} overlaps {:?} {:?}",
                a.key.kind,
                a.text,
                b.key.kind,
                b.text
            );
        }
    }
}

/// Screen position of `p` under `cam`, y down, as the labeler projects.
fn project(cam: &Cam, p: [f64; 3]) -> [f32; 2] {
    let m = matrix(cam);
    let dot = |i: usize| m[0][i] * p[0] + m[1][i] * p[1] + m[2][i] * p[2] + m[3][i];
    let w = dot(3);
    [
        ((dot(0) / w + 1.0) * 0.5 * cam.viewport.x) as f32,
        ((1.0 - dot(1) / w) * 0.5 * cam.viewport.y) as f32,
    ]
}

/// Distance from `a` to the nearest point of the box `r`, px.
fn distance(a: [f32; 2], r: [f32; 4]) -> f32 {
    let dx = (r[0] - a[0]).max(a[0] - r[2]).max(0.0);
    let dy = (r[1] - a[1]).max(a[1] - r[3]).max(0.0);
    dx.hypot(dy)
}

#[test]
fn crowded_landmarks_are_all_labelled_in_the_whole_view() {
    // #604: ten landmarks a few pixels apart in one district at Systems
    // level; all ten on screen, so all ten are labelled inside the 60,
    // nothing overlapping, at the display scales of a plain and a HiDPI
    // screen of 2560 by 1440. No landmark or hub label covers another
    // one's building. Prints, per view, the farthest a landmark label
    // ends from its building and the district names and hub marks dropped
    // (district names against the same city with nothing marked).
    let w = crowded_world();
    let plain = crowded_world_marked(false);
    let mut farthest = 0.0f32;
    for (tilt, heading) in [(0.0, 0.0), (0.5, 0.0), (0.9, 0.7)] {
        let mut cam = whole_city(&w);
        cam.tilt = tilt;
        cam.heading = heading;
        for scale in [1.0f32, 2.0] {
            let what = format!("tilt {tilt}, scale {scale}");
            let labels = place_at(&w, &cam, ZoomLevel::Systems, scale);
            assert!(labels.len() <= 60, "{what}: {} labels", labels.len());
            let want: Vec<u64> = w.landmarks.iter().map(|&f| u64::from(f)).collect();
            assert_eq!(ids(&labels, LabelKind::Landmark), want, "{what}");
            // Hub marks come after the names: all three at scale 1; at
            // scale 2 the district is too crowded for every one.
            let hubs: Vec<u64> = w.hubs.iter().map(|&f| u64::from(f)).collect();
            let got = ids(&labels, LabelKind::Hub);
            if scale == 1.0 {
                assert_eq!(got, hubs, "{what}");
            } else {
                assert!(got.iter().all(|h| hubs.contains(h)), "{what}");
            }
            assert_no_overlap(&labels, &what);
            // Where each marked building is on screen.
            let spots: Vec<(u64, [f32; 2])> = w
                .scene
                .spots
                .iter()
                .map(|s| {
                    let at = project(&cam, [s.centre[0], s.centre[1], f64::from(s.height)]);
                    (u64::from(s.file), at)
                })
                .collect();
            let half = 3.0 * scale;
            let mut far = 0.0f32;
            for l in labels
                .iter()
                .filter(|l| matches!(l.key.kind, LabelKind::Landmark | LabelKind::Hub))
            {
                let own = spots.iter().find(|s| s.0 == l.key.id).unwrap().1;
                if l.key.kind == LabelKind::Landmark {
                    far = far.max(distance(own, l.rect));
                }
                for &(id, at) in &spots {
                    let r = l.rect;
                    let covers = id != l.key.id
                        && at != own
                        && r[0] < at[0] + half
                        && at[0] - half < r[2]
                        && r[1] < at[1] + half
                        && at[1] - half < r[3];
                    assert!(
                        !covers,
                        "{what}: {} {:?} {:?} covers marked file {id} at {at:?}",
                        l.text, l.slot, l.rect
                    );
                }
            }
            farthest = farthest.max(far);
            let districts = |l: &[PlacedLabel]| {
                l.iter()
                    .filter(|l| l.key.kind == LabelKind::District)
                    .count()
            };
            let base = place_at(&plain, &cam, ZoomLevel::Systems, scale);
            // Placement time of this crowded frame, fresh labeler each time
            // (the worst case: nothing kept), median of 21; meaningful in a
            // release build.
            let mut times: Vec<f64> = (0..21)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let _ = place_at(&w, &cam, ZoomLevel::Systems, scale);
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            eprintln!(
                "{what}: farthest landmark label {far:.0} px from its building; district names {} of {} ({} dropped); hub marks {} of 3; select and place {:.3} ms median",
                districts(&labels),
                districts(&base),
                districts(&base).saturating_sub(districts(&labels)),
                got.len(),
                times[10]
            );
        }
    }
    eprintln!("farthest over all views: {farthest:.0} px");
}

#[test]
fn the_priority_order_is_landmarks_then_district_names_then_hubs() {
    // #604, QUESTIONS 62: the working default the orchestrator approved.
    let at = |k: LabelKind| LABEL_PRIORITY.iter().position(|g| g.contains(&k)).unwrap();
    assert!(at(LabelKind::Landmark) < at(LabelKind::District));
    assert!(at(LabelKind::Region) < at(LabelKind::Hub));
    assert!(at(LabelKind::District) < at(LabelKind::Hub));
    assert!(at(LabelKind::Hub) < at(LabelKind::Module));
    for k in LabelKind::ALL {
        assert_eq!(
            LABEL_PRIORITY.iter().filter(|g| g.contains(&k)).count(),
            1,
            "{k:?}"
        );
    }
}

#[test]
fn crowded_landmarks_keep_their_labels_when_module_names_fill_the_cap() {
    // #604 review: the columns are tried before module names, so 60 module
    // names cannot crowd a landmark out at Modules level.
    let w = crowded_world();
    let cam = whole_city(&w);
    for scale in [1.0f32, 2.0] {
        let labels = place_at(&w, &cam, ZoomLevel::Modules, scale);
        assert!(labels.len() <= 60);
        let want: Vec<u64> = w.landmarks.iter().map(|&f| u64::from(f)).collect();
        assert_eq!(ids(&labels, LabelKind::Landmark), want, "scale {scale}");
        assert_no_overlap(&labels, "modules");
    }
}
