//! Selection over the 1,000,000-building city: caps, coverage, street-level
//! detail, determinism, hysteresis and speed.

mod common;

use std::time::Instant;

use atlas_scene::{
    BatchKind, Caps, LodParams, Rep, SceneData, Selection, Shape, TOP_CHUNK, View, Visibility,
    select,
};
use common::{Cam, centre, million, poses};
use glam::DVec2;

/// Checks one selection against the caps and the coverage rule.
fn check(scene: &SceneData, view: &View, caps: Caps, s: &Selection, what: &str) {
    let st = &s.stats;
    assert!(st.instances <= caps.instances, "{what}: {st:?}");
    assert!(st.draw_calls <= caps.draw_calls, "{what}: {st:?}");

    // The batches really hold what the stats say, and stay in bounds.
    let mut drawn = 0;
    for b in &s.batches {
        let chunk =
            (b.chunk != TOP_CHUNK).then(|| &scene.chunks[scene.chunk_index(b.chunk).unwrap()]);
        let len = match (b.kind, chunk) {
            (BatchKind::Buildings(shape), Some(c)) => c.buildings[shape.index()].len(),
            (BatchKind::ModuleBlocks, Some(c)) => c.module_blocks.len(),
            (BatchKind::DistrictBlocks, Some(c)) => c.district_blocks.len(),
            (BatchKind::RegionBlocks, Some(c)) => c.region_blocks.len(),
            (BatchKind::ModuleBlocks, None) => scene.top.module_blocks.len(),
            (BatchKind::DistrictBlocks, None) => scene.top.district_blocks.len(),
            (BatchKind::RegionBlocks, None) => scene.top.region_blocks.len(),
            _ => panic!("{what}: plate kind among batches"),
        };
        assert!(!b.range.is_empty() && b.range.end as usize <= len, "{what}");
        drawn += b.range.len();
    }
    assert_eq!(drawn, st.instances, "{what}");
    let by_shape: u32 = st.draws_by_shape.iter().sum();
    let building_batches = s
        .batches
        .iter()
        .filter(|b| matches!(b.kind, BatchKind::Buildings(_)))
        .count();
    assert_eq!(by_shape as usize, building_batches, "{what}");

    // Building batches draw exactly the buildings of the tiles at building
    // level, each once.
    let mut want: Vec<(u32, usize, u32)> = Vec::new();
    for &(n, r) in &s.cut {
        if r == Rep::Buildings {
            let key = scene.chunk_key(n);
            for shape in Shape::ALL {
                for i in scene.shape_span(n, shape).start..scene.shape_span(n, shape).end {
                    want.push((key, shape.index(), i));
                }
            }
        }
    }
    let mut got: Vec<(u32, usize, u32)> = Vec::new();
    for b in &s.batches {
        if let BatchKind::Buildings(shape) = b.kind {
            got.extend((b.range.start..b.range.end).map(|i| (b.chunk, shape.index(), i)));
        }
    }
    want.sort_unstable();
    got.sort_unstable();
    assert_eq!(got, want, "{what}");
    assert_eq!(
        st.draw_calls as usize,
        1 + s.plates.len() + s.batches.len(),
        "{what}"
    );

    // Every module with buildings drawn as buildings has its plate drawn.
    for &(n, r) in &s.cut {
        if r == Rep::Buildings {
            for &m in scene.module_block_modules(n) {
                let p = scene.plate_of[m as usize];
                assert!(
                    s.plates.iter().any(|b| b.kind == BatchKind::ModulePlates
                        && b.range.start <= p
                        && p < b.range.end),
                    "{what}: module plate {p} missing"
                );
            }
        }
    }

    // No tile in the cut lies under another tile in the cut.
    let tiles = &scene.tiles;
    let mut in_cut = vec![false; tiles.len()];
    for &(n, _) in &s.cut {
        in_cut[n as usize] = true;
    }
    for &(n, _) in &s.cut {
        let mut p = tiles[n as usize].parent;
        while p != atlas_layout::NO_NODE {
            assert!(!in_cut[p as usize], "{what}: tile {n} drawn twice");
            p = tiles[p as usize].parent;
        }
    }

    // Every visible leaf is under a tile in the cut (no holes).
    let mut stack = vec![0u32];
    while let Some(n) = stack.pop() {
        if in_cut[n as usize] {
            continue;
        }
        let node = &tiles[n as usize];
        if view.classify(&scene.nodes[n as usize].bounds) == Visibility::Outside {
            continue;
        }
        if node.is_leaf() {
            panic!("{what}: visible leaf {n} not drawn");
        }
        stack.extend(node.children().start..node.children().end);
    }
}

#[test]
fn caps_and_coverage_hold_over_ten_thousand_poses() {
    let city = million();
    let scene = &city.scene;
    let caps = Caps::default();
    let lod = LodParams::default();
    let mut capped = 0;
    let mut max_inst = 0;
    let mut max_draws = 0;
    let mut prev: Option<Selection> = None;
    let all = poses(city.extent, 10_500, 0x5EED_0007);
    for (i, (what, cam)) in all.iter().enumerate() {
        let view = cam.view();
        // Half the poses with the previous frame fed back, half without.
        let s = select(
            scene,
            &view,
            caps,
            &lod,
            prev.as_ref().filter(|_| i % 2 == 0),
        );
        check(
            scene,
            &view,
            caps,
            &s,
            &format!("pose {i} ({what}) {cam:?}"),
        );
        capped += usize::from(s.stats.capped);
        max_inst = max_inst.max(s.stats.instances);
        max_draws = max_draws.max(s.stats.draw_calls);
        prev = Some(s);
    }
    println!(
        "{} poses: max {max_inst} instances, max {max_draws} draw calls, capped in {capped}",
        all.len()
    );
}

#[test]
fn tight_caps_hold_too() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    for caps in [
        Caps {
            instances: 1_000,
            draw_calls: 20,
        },
        Caps {
            instances: 300,
            draw_calls: 5,
        },
        Caps {
            instances: 0,
            draw_calls: 0,
        },
    ] {
        for (i, (what, cam)) in poses(city.extent, 700, 99).iter().enumerate() {
            let view = cam.view();
            let s = select(scene, &view, caps, &lod, None);
            let st = &s.stats;
            assert!(
                st.instances <= caps.instances,
                "{caps:?} pose {i} {what}: {st:?}"
            );
            // With too few draws for even the reserve, nothing is drawn
            // but the ground, which the renderer always draws.
            if caps.draw_calls > atlas_scene::RESERVED_DRAWS {
                assert!(st.draw_calls <= caps.draw_calls, "{caps:?} {i}: {st:?}");
                if !s.cut.is_empty() {
                    check(scene, &view, caps, &s, what);
                }
            } else {
                assert!(s.cut.is_empty());
            }
        }
    }
}

#[test]
fn street_level_draws_buildings_near_the_camera() {
    let city = million();
    let scene = &city.scene;
    let tiles = &scene.tiles;
    // The densest leaf: the one with the most buildings.
    let dense = (0..tiles.len() as u32)
        .filter(|&i| tiles[i as usize].is_leaf())
        .max_by_key(|&i| (tiles[i as usize].buildings.len(), std::cmp::Reverse(i)))
        .unwrap();
    let r = tiles[dense as usize].rect;
    let target = DVec2::new(
        f64::from(r.col) + f64::from(r.w) * 0.5,
        -(f64::from(r.row) + f64::from(r.h) * 0.5),
    );
    let cam = Cam::new(target, 40.0, 0.3, 50f64.to_radians());
    let view = cam.view();
    let s = select(scene, &view, Caps::default(), &LodParams::default(), None);
    check(scene, &view, Caps::default(), &s, "street");
    let rep_of = |n: u32| {
        let mut i = n;
        loop {
            if let Some(&(_, rep)) = s.cut.iter().find(|c| c.0 == i) {
                return Some(rep);
            }
            i = tiles[i as usize].parent;
            if i == atlas_layout::NO_NODE {
                return None;
            }
        }
    };
    assert_eq!(rep_of(dense), Some(Rep::Buildings), "{:?}", s.stats);
    assert!(s.stats.buildings > 0);
    println!("street level over leaf {dense}: {:?}", s.stats);
}

#[test]
fn whole_city_fits_with_merged_blocks() {
    let city = million();
    let cam = Cam::new(centre(city.extent), 9_000.0, 0.0, 0.0);
    let view = cam.view();
    let s = select(
        &city.scene,
        &view,
        Caps::default(),
        &LodParams::default(),
        None,
    );
    check(&city.scene, &view, Caps::default(), &s, "whole city");
    assert!(s.stats.district_blocks > 0 && s.stats.buildings == 0);
    println!("whole city: {:?}", s.stats);
}

#[test]
fn far_outside_draws_nothing() {
    let city = million();
    let cam = Cam::new(DVec2::new(-500_000.0, 500_000.0), 50.0, 0.0, 0.5);
    let s = select(
        &city.scene,
        &cam.view(),
        Caps::default(),
        &LodParams::default(),
        None,
    );
    assert!(s.cut.is_empty() && s.batches.is_empty() && s.plates.is_empty());
    assert_eq!(s.stats.draw_calls, 1);
}

#[test]
fn selection_is_deterministic() {
    let city = million();
    let lod = LodParams::default();
    for (_, cam) in poses(city.extent, 300, 4242) {
        let view = cam.view();
        let a = select(&city.scene, &view, Caps::default(), &lod, None);
        let b = select(&city.scene, &view, Caps::default(), &lod, None);
        assert_eq!(a, b);
        let c = select(&city.scene, &view, Caps::default(), &lod, Some(&a));
        let d = select(&city.scene, &view, Caps::default(), &lod, Some(&a));
        assert_eq!(c, d);
    }
}

/// Level covering each leaf, or `None` where the leaf is not drawn.
fn leaf_levels(scene: &SceneData, s: &Selection) -> Vec<Option<Rep>> {
    let tiles = &scene.tiles;
    let mut rep = vec![None; tiles.len()];
    for &(n, r) in &s.cut {
        rep[n as usize] = Some(r);
    }
    // Parents come before children in tile order.
    for i in 1..tiles.len() {
        if rep[i].is_none() {
            rep[i] = rep[tiles[i].parent as usize];
        }
    }
    (0..tiles.len())
        .filter(|&i| tiles[i].is_leaf())
        .map(|i| rep[i])
        .collect()
}

/// Leaves drawn in both selections whose level differs.
fn level_changes(scene: &SceneData, a: &Selection, b: &Selection) -> usize {
    leaf_levels(scene, a)
        .iter()
        .zip(leaf_levels(scene, b))
        .filter(|(x, y)| x.is_some() && y.is_some() && **x != *y)
        .count()
}

/// Zooming in and out by 4% around a level boundary changes levels without
/// the previous frame, and holds them still with it.
#[test]
fn hysteresis_stops_flicker_at_level_boundaries() {
    let city = million();
    let scene = &city.scene;
    let lod = LodParams::default();
    let caps = Caps::default();
    let base = Cam::new(centre(city.extent), 0.0, 0.4, 30f64.to_radians());
    let at = |d: f64| {
        Cam {
            distance: d,
            ..base
        }
        .view()
    };
    let mut boundaries = 0;
    let mut d = 30.0;
    while d < 20_000.0 {
        let a = select(scene, &at(d), caps, &lod, None);
        let b = select(scene, &at(d * 1.04), caps, &lod, None);
        if level_changes(scene, &a, &b) > 0 && !a.stats.capped && !b.stats.capped {
            boundaries += 1;
            // Start zoomed in, then go back and forth: no level may change.
            let mut s = a.clone();
            for k in 0..6 {
                let dist = if k % 2 == 0 { d * 1.04 } else { d };
                let next = select(scene, &at(dist), caps, &lod, Some(&s));
                assert_eq!(
                    level_changes(scene, &a, &next),
                    0,
                    "flicker at step {k}, distance {dist}"
                );
                s = next;
            }
            // Zooming out well past the band does change levels.
            let far = select(scene, &at(d * 1.3), caps, &lod, Some(&s));
            assert!(level_changes(scene, &a, &far) > 0, "stuck at {d}");
        }
        d *= 1.05;
    }
    assert!(boundaries >= 2, "only {boundaries} level boundaries found");
    println!("hysteresis held at {boundaries} level boundaries");
}

/// Micro-benchmark, printed in the test output. The timing assertion lives
/// in the release run (see the pull request); here it only must finish.
#[test]
fn select_timing() {
    let city = million();
    println!(
        "1,000,000 buildings: scene data with its tile trees {:.1} ms, {} chunks, {:.1} MB, {} split modules of {}",
        city.scene_time.as_secs_f64() * 1e3,
        city.scene.chunks.len(),
        city.scene.heap_bytes() as f64 / 1e6,
        city.scene.split_modules,
        city.scene.module_plates.len(),
    );
    let lod = LodParams::default();
    let views: Vec<View> = poses(city.extent, 2_000, 77)
        .iter()
        .map(|(_, c)| c.view())
        .collect();
    let mut times = Vec::with_capacity(views.len());
    let mut prev = None;
    for v in &views {
        let t = Instant::now();
        let s = select(&city.scene, v, Caps::default(), &lod, prev.as_ref());
        times.push(t.elapsed().as_secs_f64() * 1e3);
        prev = Some(s);
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "select over {} poses: mean {mean:.3} ms, median {:.3} ms, p99 {:.3} ms, max {:.3} ms",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 99 / 100],
        times[times.len() - 1],
    );
}

/// Issue #179: a tile's bounds hold the tallest height a lens can give its
/// buildings (40, SDD 4.1), not only the heights the city was built with.
/// The city here is built at lens height 1, so its own heights are all 1; a
/// camera low and tilted over a tile whose footprint lies just below the
/// bottom of the view, but whose buildings would reach into it at height 40,
/// must still draw that tile.
#[test]
fn tile_bounds_cover_lens_heights() {
    use atlas_layout::{SyntheticParams, generate};
    use atlas_scene::{Aabb, LENS_MAX_HEIGHT, SceneInput, synthetic_input, synthetic_unit_count};

    const LENS_MAX: f64 = LENS_MAX_HEIGHT as f64;
    let seed = 179;
    let mut city = generate(&SyntheticParams {
        buildings: 20_000,
        seed,
        ..SyntheticParams::default()
    });
    for b in &mut city.buildings {
        b.height = 1.0;
    }
    let files = synthetic_input(&city, seed);
    let scene = SceneData::build(
        &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
        common::LEAF_CELLS,
    );
    let tiles = &scene.tiles;
    let lens_shapes = [Shape::Tower, Shape::TestTower, Shape::Hall, Shape::Drum];
    let tall = |n: u32| {
        lens_shapes
            .iter()
            .any(|&s| !scene.shape_span(n, s).is_empty())
    };

    // Every tile with a building a lens can raise has bounds up to 40.
    for n in 0..tiles.len() as u32 {
        if tall(n) {
            let top = scene.nodes[n as usize].bounds.max[2];
            assert!(top >= LENS_MAX, "tile {n} bounds top {top}");
        }
    }

    // A pose that shows it: the leaf's footprint is outside the view, its
    // buildings at full lens height are inside, and the selection draws it.
    let mut found = 0;
    for leaf in (0..tiles.len() as u32).filter(|&i| tiles[i as usize].is_leaf()) {
        if !tall(leaf) {
            continue;
        }
        let b = scene.nodes[leaf as usize].bounds;
        let footprint = Aabb {
            min: [b.min[0], b.min[1], 0.0],
            max: [b.max[0], b.max[1], 1.0],
        };
        let raised = Aabb {
            min: footprint.min,
            max: [b.max[0], b.max[1], LENS_MAX],
        };
        let mid = DVec2::new((b.min[0] + b.max[0]) * 0.5, (b.min[1] + b.max[1]) * 0.5);
        // Looking north, 75 degrees from straight down, target ahead of the
        // tile so the tile sits under the bottom edge of the view.
        let Some(cam) = (1..400).map(|k| f64::from(k) * 0.5).find_map(|ahead| {
            let cam = Cam::new(mid + DVec2::new(0.0, ahead), 30.0, 0.0, 75f64.to_radians());
            let view = cam.view();
            (view.classify(&footprint) == Visibility::Outside
                && view.classify(&raised) != Visibility::Outside)
                .then_some(cam)
        }) else {
            continue;
        };
        let view = cam.view();
        let s = select(&scene, &view, Caps::default(), &LodParams::default(), None);
        check(&scene, &view, Caps::default(), &s, &format!("leaf {leaf}"));
        let mut i = leaf;
        let drawn = loop {
            if s.cut.iter().any(|c| c.0 == i) {
                break true;
            }
            i = tiles[i as usize].parent;
            if i == atlas_layout::NO_NODE {
                break false;
            }
        };
        assert!(drawn, "leaf {leaf} culled at {cam:?}: {:?}", s.stats);
        found += 1;
        if found == 20 {
            break;
        }
    }
    assert!(found > 0, "no pose found that tests the tall bounds");
}
