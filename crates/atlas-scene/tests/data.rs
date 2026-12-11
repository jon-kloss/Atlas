//! Scene data layout: every tile has three complete forms of its buildings,
//! in contiguous ranges, with small local positions.

mod common;

use std::collections::BTreeSet;

use atlas_layout::{SyntheticParams, TileTree, generate};
use atlas_scene::{ANCHOR_CELLS, Rep, SceneData};

fn scene(n: u32, seed: u64, leaf: u32) -> (atlas_layout::SyntheticCity, SceneData) {
    let city = generate(&SyntheticParams {
        buildings: n,
        seed,
        ..SyntheticParams::default()
    });
    let tree = TileTree::build(
        city.extent,
        &city.buildings,
        &city.modules,
        &city.districts,
        leaf,
    );
    let s = SceneData::build(&city, tree);
    (city, s)
}

#[test]
fn every_tile_has_one_block_per_module_and_district_part() {
    let (city, s) = scene(40_000, 21, 32);
    let tree = &s.tree;
    let mut next_m = 0;
    let mut next_d = 0;
    for (i, node) in tree.nodes.iter().enumerate() {
        let sn = &s.nodes[i];
        // Ranges follow node order without gaps.
        assert_eq!(sn.module_blocks.start, next_m);
        assert_eq!(sn.district_blocks.start, next_d);
        next_m = sn.module_blocks.end;
        next_d = sn.district_blocks.end;
        let mut modules = BTreeSet::new();
        let mut districts = BTreeSet::new();
        for &b in &tree.building_order[node.buildings.range()] {
            let m = city.buildings[b as usize].module;
            modules.insert(m);
            districts.insert(city.modules[m as usize].parent);
        }
        assert_eq!(sn.module_blocks.len() as usize, modules.len(), "tile {i}");
        assert_eq!(
            sn.district_blocks.len() as usize,
            districts.len(),
            "tile {i}"
        );
        for rep in Rep::ALL {
            assert_eq!(s.span(i as u32, rep).is_empty(), node.buildings.is_empty());
        }
        // A block is no bigger than its tile's bounds and as tall as a
        // building can be.
        let origin = s.anchor_origin(i as u32);
        for blk in s.module_blocks[sn.module_blocks.range()]
            .iter()
            .chain(&s.district_blocks[sn.district_blocks.range()])
        {
            assert!((1.0..=40.0).contains(&blk.height), "{blk:?}");
            let x0 = origin[0] + f64::from(blk.local_xy[0]);
            let y0 = origin[1] + f64::from(blk.local_xy[1]);
            let b = &sn.bounds;
            assert!(x0 >= b.min[0] - 1e-3 && y0 >= b.min[1] - 1e-3, "tile {i}");
            assert!(x0 + f64::from(blk.size[0]) <= b.max[0] + 1e-3);
            assert!(y0 + f64::from(blk.size[1]) <= b.max[1] + 1e-3);
        }
    }
    assert_eq!(next_m as usize, s.module_blocks.len());
    assert_eq!(next_d as usize, s.district_blocks.len());
}

#[test]
fn child_bounds_sit_inside_parent_bounds() {
    let (_, s) = scene(30_000, 8, 64);
    for (i, node) in s.tree.nodes.iter().enumerate() {
        for c in node.children().range() {
            assert!(s.nodes[i].bounds.contains(&s.nodes[c].bounds));
        }
    }
}

#[test]
fn local_positions_stay_small() {
    let common::Built { scene: s, .. } = common::million();
    let limit = (ANCHOR_CELLS + 8) as f32;
    assert!(s.anchor_depth > 0);
    for b in &s.buildings {
        assert!(
            b.local_xy[0].abs() <= limit && b.local_xy[1].abs() <= limit,
            "{b:?}"
        );
    }
    for (i, n) in s.tree.nodes.iter().enumerate() {
        if n.depth >= s.anchor_depth {
            for blk in &s.module_blocks[s.nodes[i].module_blocks.range()] {
                assert!(blk.local_xy[0].abs() <= limit && blk.local_xy[1].abs() <= limit);
            }
        }
    }
}

#[test]
fn scene_build_is_deterministic() {
    let (_, a) = scene(20_000, 5, 64);
    let (_, b) = scene(20_000, 5, 64);
    assert_eq!(a.buildings, b.buildings);
    assert_eq!(a.module_blocks, b.module_blocks);
    assert_eq!(a.district_blocks, b.district_blocks);
    assert_eq!(a.nodes, b.nodes);
}

#[test]
fn tiny_cities_build() {
    for n in [0, 1, 5] {
        let (_, s) = scene(n, 1, 64);
        assert_eq!(s.buildings.len(), n as usize);
    }
}
