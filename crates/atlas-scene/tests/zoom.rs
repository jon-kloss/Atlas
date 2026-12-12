//! Zoom levels (SDD 4.2): the level sequence over the scripted path, the
//! probe's measures on synthetic scenes, the opening level of small
//! projects, region blocks for a city of more than 24 units, and the cost
//! of the probe.

mod common;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use atlas_layout::{City, Container, Rect, SyntheticParams, TileTree, generate};
use atlas_scene::{
    BatchKind, Caps, ColourSource, DEFAULT_FRAMES, HYSTERESIS, LensPlan, LensValues, LodParams,
    PLOT_INSET, Rep, SceneData, SceneInput, Selection, Shape, ThemeRamps, ZoomLevel, ZoomProbe,
    ZoomState, build_lens_set, next_level, opening_level, poses, probe, select, synthetic_input,
    synthetic_unit_count,
};
use common::{Cam, centre, million};
use glam::DVec2;

/// The record's own height: what the shown lens gives before any lens set.
fn own_height(scene: &SceneData) -> impl Fn(Shape, u32) -> f32 + '_ {
    |s, i| scene.buildings[s.index()][i as usize].height
}

/// One frame of the path: the level before, the measures, the level after.
struct Step {
    before: ZoomLevel,
    probe: ZoomProbe,
    after: ZoomLevel,
}

/// Milliseconds at frame `i` of a 60 frames per second run.
fn ms(i: usize) -> f64 {
    i as f64 * 1000.0 / 60.0
}

/// Flies the gate path with the zoom rules of `lod`, as the map does: the
/// level is updated once per drawn frame through [`ZoomState`].
fn fly(scene: &SceneData, extent: (u32, u32), lod: &LodParams) -> Vec<Step> {
    let mut prev: Option<Selection> = None;
    let mut state = ZoomState::new(opening_level(scene.building_count()));
    let mut out = Vec::new();
    for (i, p) in poses(extent, DEFAULT_FRAMES).into_iter().enumerate() {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = cam.view();
        let s = select(scene, &view, Caps::default(), lod, prev.as_ref());
        let pr = probe(scene, &view, &s, lod, own_height(scene));
        let before = state.level();
        let after = state.update(&pr, ms(i), lod.min_dwell_ms);
        out.push(Step {
            before,
            probe: pr,
            after,
        });
        prev = Some(s);
    }
    out
}

/// Frames of the low pass at street level where the camera crosses many
/// buildings of every size.
const LOW_PASS: std::ops::RangeInclusive<usize> = 1183..=1378;

/// What a run did: level changes on the whole path and in the low pass, and
/// the fewest frames between leaving a level and coming back to it.
#[derive(Debug)]
#[allow(dead_code, reason = "printed through Debug")]
struct Summary {
    changes: usize,
    low_pass: usize,
    fastest_return: Option<usize>,
}

fn summary(steps: &[Step]) -> Summary {
    let mut left: Vec<(usize, ZoomLevel)> = Vec::new();
    let mut fastest_return: Option<usize> = None;
    let mut changes = 0;
    let mut low_pass = 0;
    for (i, s) in steps.iter().enumerate() {
        if s.after == s.before {
            continue;
        }
        changes += 1;
        low_pass += usize::from(LOW_PASS.contains(&i));
        if let Some(&(j, _)) = left.iter().rev().find(|&&(_, l)| l == s.after) {
            fastest_return = Some(fastest_return.map_or(i - j, |f| f.min(i - j)));
        }
        left.push((i, s.before));
    }
    Summary {
        changes,
        low_pass,
        fastest_return,
    }
}

fn sequence(steps: &[Step]) -> Vec<(usize, ZoomLevel)> {
    steps
        .iter()
        .enumerate()
        .filter(|(i, s)| *i == 0 || s.after != s.before)
        .map(|(i, s)| (i, s.after))
        .collect()
}

/// The scripted path over the 1,000,000-building city with the SDD's rules
/// (the defaults): the way in reaches Systems, Modules, Files and Symbols in
/// order; the way out ends at Systems; every change crossed its 10% band,
/// so no level changes back and forth while a measure stays inside a band;
/// and the sequence is pinned.
#[test]
fn scripted_path_levels_go_in_and_back_out() {
    let city = million();
    let lod = LodParams::default();
    let steps = fly(&city.scene, city.extent, &lod);
    assert_eq!(steps[0].before, ZoomLevel::Systems);
    for (i, s) in steps.iter().enumerate() {
        if s.after == s.before {
            continue;
        }
        // The first step of a change crossed its band.
        let up = s.after > s.before;
        let rule = if up {
            s.before
        } else {
            s.before.coarser().unwrap()
        };
        let (m, t) = s.probe.rule(rule).unwrap();
        if up {
            assert!(m > t, "frame {i}: up at {m} <= {t}");
        } else {
            assert!(
                m < t * (1.0 - HYSTERESIS),
                "frame {i}: down at {m} >= 90% of {t}"
            );
        }
    }
    let first = |l: ZoomLevel| steps.iter().position(|s| s.after == l);
    let arrivals: Vec<usize> = [ZoomLevel::Modules, ZoomLevel::Files, ZoomLevel::Symbols]
        .iter()
        .map(|&l| first(l).unwrap_or_else(|| panic!("{l:?} never reached")))
        .collect();
    assert!(arrivals.windows(2).all(|w| w[0] < w[1]), "{arrivals:?}");
    // Before the low pass, which starts at path time 0.42.
    let frame_at = |t: f64| (t * f64::from(DEFAULT_FRAMES - 1)) as usize;
    assert!(arrivals[2] <= frame_at(0.42), "{arrivals:?}");
    assert_eq!(steps.last().unwrap().after, ZoomLevel::Systems);

    let mut h = DefaultHasher::new();
    for s in &steps {
        s.after.number().hash(&mut h);
    }
    let hash = h.finish();
    println!(
        "SDD rules: {:?}, sequence {:?}, hash {hash:#018x}",
        summary(&steps),
        sequence(&steps)
    );
    let again = fly(&city.scene, city.extent, &lod);
    assert!(
        steps
            .iter()
            .zip(&again)
            .all(|(a, b)| a.after == b.after && a.probe == b.probe)
    );
    assert_eq!(hash, PINNED, "level sequence hash is {hash:#018x}");
}

/// The level sequence of the gate path over the 1,000,000-building city
/// with the SDD's rules. A change here means the levels a user sees on the
/// path changed: say so in the pull request.
const PINNED: u64 = 0x1135_dd7e_c902_e99e;

/// The candidate rules against street-level flicker (awaiting Jon), over
/// the gate path. Both keep the way in and out, and no level comes back
/// within 200 ms (12 frames) of being left. The neighbourhood rule also
/// keeps the low pass to a handful of changes; the dwell rule only spaces
/// them out (9 changes in the low pass, measured), so the handful is
/// asserted for it at its measured count, to catch a change.
#[test]
fn candidate_rules_stop_street_level_flicker() {
    let city = million();
    for (name, lod, max_low_pass) in [
        ("neighbourhood", LodParams::neighbourhood(), 4),
        ("dwell", LodParams::dwell(), 9),
    ] {
        let steps = fly(&city.scene, city.extent, &lod);
        let sum = summary(&steps);
        println!("{name}: {sum:?}, sequence {:?}", sequence(&steps));
        assert!(sum.low_pass <= max_low_pass, "{name}: {sum:?}");
        assert!(
            sum.fastest_return.is_none_or(|f| f >= 12),
            "{name}: {sum:?}"
        );
        let first = |l: ZoomLevel| steps.iter().position(|s| s.after == l);
        for l in [ZoomLevel::Modules, ZoomLevel::Files] {
            assert!(first(l).is_some(), "{name}: {l:?} never reached");
        }
        assert_eq!(steps.last().unwrap().after, ZoomLevel::Systems, "{name}");
    }
}

/// The table for the report: the SDD's rules and three candidates over the
/// whole path and the low pass. Run with `--release -- --ignored`.
#[test]
#[ignore = "report table: run in release"]
fn candidate_table() {
    let city = million();
    let both = LodParams {
        median_reach: Some(2.0),
        ..LodParams::dwell()
    };
    for (name, lod) in [
        ("SDD defaults", LodParams::default()),
        ("K=96 + 2x reach", LodParams::neighbourhood()),
        ("K=1 + 200 ms dwell", LodParams::dwell()),
        ("K=1 + 200 ms dwell + 2x reach", both),
    ] {
        let steps = fly(&city.scene, city.extent, &lod);
        let f = |l: ZoomLevel| steps.iter().any(|s| s.after == l);
        println!(
            "{name}: {:?}, Symbols {}, Code {}",
            summary(&steps),
            f(ZoomLevel::Symbols),
            f(ZoomLevel::Code)
        );
    }
}

/// The semantics question: a camera at rest over one large building among
/// small ones. With the SDD's rule the building's own width opens Symbols;
/// with the neighbourhood median it does not, because the median is of the
/// small neighbours. The other candidates keep the SDD's measure.
#[test]
fn large_building_among_small_ones() {
    let (city, scene) = small_scene(20_000, 9);
    // A building of the largest size; most buildings around it are small.
    let big = (0..city.buildings.len())
        .find(|&i| city.buildings[i].bucket == 7)
        .expect("a bucket-7 building");
    let b = &city.buildings[big];
    let side = f64::from(b.bucket) + 1.0;
    let target = DVec2::new(
        f64::from(b.col) + side * 0.5,
        -(f64::from(b.row) + side * 0.5),
    );
    let drawn = side * (1.0 - 2.0 * f64::from(PLOT_INSET));
    let probe_view = Cam::new(target, 100.0, 0.0, 0.0).view();
    // Distance at which the building is 320 px wide, seen from above.
    let d = drawn * probe_view.px_per_rad / 320.0;
    let view = Cam::new(target, d, 0.0, 0.0).view();
    let both = LodParams {
        median_reach: Some(2.0),
        ..LodParams::dwell()
    };
    let mut reached = Vec::new();
    for (name, lod) in [
        ("SDD defaults", LodParams::default()),
        ("K=96 + 2x reach", LodParams::neighbourhood()),
        ("K=1 + 200 ms dwell", LodParams::dwell()),
        ("K=1 + 200 ms dwell + 2x reach", both),
    ] {
        let s = select(&scene, &view, Caps::default(), &lod, None);
        let p = probe(&scene, &view, &s, &lod, own_height(&scene));
        let mut state = ZoomState::new(ZoomLevel::Systems);
        for i in 0..120 {
            state.update(&p, ms(i), lod.min_dwell_ms);
        }
        println!("{name}: {:?} ({p:?})", state.level());
        reached.push(state.level());
    }
    assert!(reached[0] >= ZoomLevel::Symbols, "{reached:?}");
    assert!(reached[1] < ZoomLevel::Symbols, "{reached:?}");
    assert_eq!(reached[2], reached[0]);
}

/// Cost of `probe` plus `next_level` per frame over the gate path, on the
/// 1,000,000-building city. Run with `--release -- --ignored`.
#[test]
#[ignore = "timing: run in release"]
fn probe_costs_under_a_tenth_of_a_millisecond() {
    let city = million();
    let scene = &city.scene;
    let mut prev: Option<Selection> = None;
    let mut level = ZoomLevel::Systems;
    let mut times = Vec::new();
    for p in poses(city.extent, DEFAULT_FRAMES) {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let view = cam.view();
        let s = select(
            scene,
            &view,
            Caps::default(),
            &LodParams::default(),
            prev.as_ref(),
        );
        let t = Instant::now();
        let pr = probe(scene, &view, &s, &LodParams::default(), own_height(scene));
        level = next_level(level, &pr);
        times.push(t.elapsed().as_secs_f64() * 1e3);
        prev = Some(s);
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let p99 = times[times.len() * 99 / 100];
    let max = *times.last().unwrap();
    println!(
        "probe + next_level over {} frames: mean {mean:.4} ms, p99 {p99:.4} ms, max {max:.4} ms (last level {level})",
        times.len()
    );
    assert!(mean < 0.1, "mean {mean} ms");
}

fn small_scene(buildings: u32, seed: u64) -> (City, SceneData) {
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        TileTree::build(&city, 64),
    );
    (city, scene)
}

/// Straight down over one building: its width is its drawn width at the
/// eye's distance, its facade is not seen, and the district is its
/// rectangle's larger side. Pixels are physical: the same view on a surface
/// twice as large measures twice the pixels.
#[test]
fn probe_measures_a_known_view() {
    let (city, scene) = small_scene(5_000, 3);
    let b = &city.buildings[123];
    let side = f64::from(b.bucket) + 1.0;
    let target = DVec2::new(
        f64::from(b.col) + side * 0.5,
        -(f64::from(b.row) + side * 0.5),
    );
    let cam = Cam::new(target, 200.0, 0.0, 0.0);
    let view = cam.view();
    let s = select(&scene, &view, Caps::default(), &LodParams::default(), None);
    let p = probe(&scene, &view, &s, &LodParams::default(), own_height(&scene));
    let px = view.px_per_rad / 200.0;
    // The SDD's rule: the building under the centre, at its drawn width.
    let drawn = side * (1.0 - 2.0 * f64::from(PLOT_INSET));
    assert!(
        (p.centre_building_px - drawn * px).abs() < 1e-6 * px,
        "{p:?}"
    );
    // The neighbourhood candidate: the median width of the 96 buildings
    // nearest the centre, by brute force over every building.
    let lod_k = LodParams::neighbourhood();
    let pk = probe(&scene, &view, &s, &lod_k, own_height(&scene));
    let inset = 1.0 - 2.0 * f64::from(PLOT_INSET);
    let mut near: Vec<(f64, f64)> = city
        .buildings
        .iter()
        .map(|o| {
            let s = f64::from(o.bucket) + 1.0;
            let x0 = f64::from(o.col) + s * f64::from(PLOT_INSET);
            let y1 = -(f64::from(o.row) + s * f64::from(PLOT_INSET));
            let (x1, y0) = (x0 + s * inset, y1 - s * inset);
            let dx = (x0 - target.x).max(target.x - x1).max(0.0);
            let dy = (y0 - target.y).max(target.y - y1).max(0.0);
            (dx * dx + dy * dy, s * inset)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut widths: Vec<f64> = near[..lod_k.centre_k].iter().map(|n| n.1).collect();
    widths.sort_by(f64::total_cmp);
    let want = widths[widths.len() / 2] * px;
    assert!(
        (pk.centre_building_px - want).abs() < 0.01 * want,
        "{pk:?} vs {want}"
    );
    let d = &city.districts[city.modules[b.module as usize].parent as usize].rect;
    let w = f64::from(d.w.max(d.h));
    assert!(
        (p.centre_district_px - w * px).abs() < 1e-6 * w * px,
        "{p:?}"
    );
    assert_eq!((p.view_short_px, p.view_h_px), (1440.0, 1440.0));
    assert!(p.median_building_px > 0.0);

    let mut big = cam;
    big.viewport *= 2.0;
    let view2 = big.view();
    let s2 = select(&scene, &view2, Caps::default(), &LodParams::default(), None);
    let p2 = probe(
        &scene,
        &view2,
        &s2,
        &LodParams::default(),
        own_height(&scene),
    );
    assert!((p2.centre_building_px - 2.0 * p.centre_building_px).abs() < 1e-6);
    assert!((p2.centre_district_px - 2.0 * p.centre_district_px).abs() < 1e-6);
    assert_eq!((p2.view_short_px, p2.view_h_px), (2880.0, 2880.0));

    // Tilted, the facade shows; at the lens height the caller gives.
    let tilted = Cam::new(target, 200.0, 0.0, 1.0).view();
    let s3 = select(
        &scene,
        &tilted,
        Caps::default(),
        &LodParams::default(),
        None,
    );
    let low = probe(&scene, &tilted, &s3, &LodParams::default(), |_, _| 1.0);
    let high = probe(&scene, &tilted, &s3, &LodParams::default(), |_, _| 10.0);
    assert!(low.centre_facade_px > 0.0 && high.centre_facade_px > 5.0 * low.centre_facade_px);
    assert_eq!(low.centre_building_px, high.centre_building_px);
    // Seen from straight above, facades nearly vanish.
    let above = probe(&scene, &view, &s, &LodParams::default(), |_, _| 10.0);
    assert!(
        above.centre_facade_px < 0.2 * high.centre_facade_px,
        "{above:?} {high:?}"
    );
}

/// The median grows as the camera comes down and does not depend on what
/// the cut draws the tiles as.
#[test]
fn median_follows_the_distance() {
    let (city, scene) = small_scene(20_000, 4);
    let c = centre(city.extent);
    let mut last = 0.0;
    for d in [4_000.0, 1_000.0, 250.0, 60.0] {
        let view = Cam::new(c, d, 0.0, 0.0).view();
        let s = select(&scene, &view, Caps::default(), &LodParams::default(), None);
        let p = probe(&scene, &view, &s, &LodParams::default(), own_height(&scene));
        assert!(p.median_building_px > last, "{d}: {p:?}");
        last = p.median_building_px;
    }
}

#[test]
fn small_projects_open_at_files_or_symbols() {
    for (n, want) in [
        (29, ZoomLevel::Files),
        (1, ZoomLevel::Symbols),
        (30, ZoomLevel::Systems),
    ] {
        let (_, scene) = small_scene(n, 7);
        assert_eq!(scene.building_count(), n as usize);
        assert_eq!(opening_level(scene.building_count()), want, "{n} files");
    }
}

/// A synthetic city of 40 units (districts), grouped into 5 regions of 8 as
/// the survey groups more than 24 units by top-level folder.
fn regions_city() -> City {
    let mut p = SyntheticParams {
        buildings: 4_570,
        seed: 40,
        ..SyntheticParams::default()
    };
    p.modules_per_district.median = 8;
    p.modules_per_district.sigma = 0.5;
    p.modules_per_district.max = 40;
    let mut city = generate(&p);
    assert_eq!(city.districts.len(), 40);
    let per = 8;
    for r in 0..city.districts.len().div_ceil(per) {
        let ds = r * per..((r + 1) * per).min(city.districts.len());
        let (mut c0, mut r0, mut c1, mut r1) = (u32::MAX, u32::MAX, 0, 0);
        for d in ds.clone() {
            let rect = city.districts[d].rect;
            city.districts[d].parent = r as u32;
            c0 = c0.min(rect.col);
            r0 = r0.min(rect.row);
            c1 = c1.max(rect.col + rect.w);
            r1 = r1.max(rect.row + rect.h);
        }
        city.regions.push(Container {
            rect: Rect {
                col: c0,
                row: r0,
                w: c1 - c0,
                h: r1 - r0,
            },
            parent: u32::MAX,
            first_child: ds.start as u32,
            child_count: ds.len() as u32,
        });
    }
    city
}

/// More than 24 units: selection starts from region blocks, which give way
/// to district blocks by the per-tile rule; the caps hold over a sweep and
/// the gate path; region blocks are whole and lenses aggregate them.
#[test]
fn forty_unit_city_starts_from_region_blocks() {
    let city = regions_city();
    let files = synthetic_input(&city, 40);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let scene = SceneData::build(&input, TileTree::build(&city, 32));
    assert!(scene.has_regions());
    assert_eq!(scene.coarsest_rep(), Rep::Regions);
    assert_eq!(scene.region_plates.len(), 5);

    // Every tile has one region block per region part.
    for (i, node) in scene.tree.nodes.iter().enumerate() {
        let mut regions: Vec<u32> = Vec::new();
        for &b in &scene.tree.building_order[node.buildings.range()] {
            let d = city.modules[city.buildings[b as usize].module as usize].parent;
            let r = city.districts[d as usize].parent;
            if !regions.contains(&r) {
                regions.push(r);
            }
        }
        assert_eq!(
            scene.span(i as u32, Rep::Regions).len() as usize,
            regions.len()
        );
    }
    // The root's region blocks hold the whole city: 5 blocks.
    assert_eq!(scene.span(0, Rep::Regions).len(), 5);

    // From far away the whole city is region blocks, plates first.
    let c = centre(city.extent);
    let far = Cam::new(c, 60_000.0, 0.0, 0.0).view();
    let s = select(&scene, &far, Caps::default(), &LodParams::default(), None);
    assert!(s.cut.iter().all(|&(_, r)| r == Rep::Regions), "{:?}", s.cut);
    assert_eq!(s.stats.region_blocks, 5);
    assert_eq!(s.stats.district_blocks + s.stats.buildings, 0);
    assert_eq!(s.plates[0].kind, BatchKind::RegionPlates);
    assert_eq!(s.batches[0].kind, BatchKind::RegionBlocks);
    let mid = Cam::new(c, 6_000.0, 0.0, 0.0).view();
    let s = select(&scene, &mid, Caps::default(), &LodParams::default(), None);
    assert!(s.stats.district_blocks > 0, "{:?}", s.stats);

    // Caps over random poses and the gate path, with hysteresis fed back.
    let caps = Caps::default();
    let mut prev: Option<Selection> = None;
    let views: Vec<_> = common::poses(city.extent, 300, 11)
        .into_iter()
        .map(|(_, cam)| cam.view())
        .chain([far, mid])
        .chain(
            poses(city.extent, 600)
                .into_iter()
                .map(|p| Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view()),
        )
        .collect();
    let mut seen = [false; 4];
    for (i, v) in views.iter().enumerate() {
        let s = select(&scene, v, caps, &LodParams::default(), prev.as_ref());
        assert!(s.stats.instances <= caps.instances, "{i}: {:?}", s.stats);
        assert!(s.stats.draw_calls <= caps.draw_calls, "{i}: {:?}", s.stats);
        for &(_, r) in &s.cut {
            seen[r as usize] = true;
        }
        prev = Some(s);
    }
    assert_eq!(seen, [true; 4]);

    // A camera resting on the region-to-district threshold, moving by a few
    // percent either way inside the 10% band, settles once and then never
    // flips a tile between region and district blocks.
    let lod = LodParams::default();
    let px_per_rad = far.px_per_rad;
    let mut prev: Option<Selection> = None;
    let mut changes = 0;
    for i in 0..200 {
        // The root's nearest point sits about at the eye height straight
        // down: scale = px_per_rad / distance.
        let wobble = 1.0 + 0.04 * (f64::from(i) * 0.7).sin();
        let d = px_per_rad / (lod.district_px_per_cell * 0.95 * wobble);
        let v = Cam::new(c, d, 0.0, 0.0).view();
        let s = select(&scene, &v, caps, &lod, prev.as_ref());
        if let Some(p) = &prev {
            changes += usize::from(p.cut != s.cut);
        }
        prev = Some(s);
    }
    assert!(changes <= 1, "{changes} cut changes on the threshold");

    // Lens sets carry region blocks: the area-weighted mean of their files.
    let plan = LensPlan::new(&input, &scene);
    let vals: Vec<f32> = (0..files.len()).map(|i| (i % 97) as f32).collect();
    let set = build_lens_set(
        &input,
        &plan,
        &scene,
        &LensValues {
            height: &vals,
            colour: ColourSource::Sequential(&vals),
        },
        ThemeRamps::NIGHT,
    )
    .unwrap();
    assert_eq!(set.region_blocks.len(), scene.region_blocks.len());
    let mut by_file = vec![0.0f32; files.len()];
    for s in 0..atlas_scene::SHAPE_COUNT {
        for (rec, got) in scene.buildings[s].iter().zip(&set.buildings[s]) {
            by_file[rec.file as usize] = got.0;
        }
    }
    let region_of = |f: usize| {
        let d = city.modules[city.buildings[f].module as usize].parent;
        city.districts[d as usize].parent as usize
    };
    // The root's blocks are in the order its buildings first name them.
    let mut order: Vec<usize> = Vec::new();
    for &f in &scene.tree.building_order {
        if !order.contains(&region_of(f as usize)) {
            order.push(region_of(f as usize));
        }
    }
    let root = scene.span(0, Rep::Regions);
    for (r, &k) in (root.start..root.end).zip(&order) {
        let (mut a, mut h) = (0.0f64, 0.0f64);
        for (f, b) in city.buildings.iter().enumerate() {
            if region_of(f) == k && files[f].shape != Shape::Ghost {
                let w = (f64::from(b.bucket + 1) * (1.0 - 2.0 * f64::from(PLOT_INSET))).powi(2);
                a += w;
                h += w * f64::from(by_file[f]);
            }
        }
        let got = set.region_blocks[r as usize].0;
        assert!(
            (f64::from(got) - h / a).abs() < 1e-3,
            "region {k}: {got} vs {}",
            h / a
        );
    }
}
