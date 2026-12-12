//! Scene data layout: every tile has three complete forms of its buildings,
//! in contiguous ranges, with small local positions; buildings sit in the
//! array of their shape, each exactly once.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use atlas_core::NodeId;
use atlas_layout::{SyntheticCity, SyntheticParams, TileTree, generate};
use atlas_scene::{
    ANCHOR_CELLS, BuildingFlags, FLAT_HEIGHT, FileIn, GHOST_BLOCK_RGB, GHOST_HEIGHT, PLOT_INSET,
    Rep, SHAPE_COUNT, SceneData, SceneInput, Shape, pack_rgba, synthetic_input,
    synthetic_unit_count,
};

fn city(n: u32, seed: u64) -> SyntheticCity {
    generate(&SyntheticParams {
        buildings: n,
        seed,
        ..SyntheticParams::default()
    })
}

fn build(city: &SyntheticCity, files: &[FileIn], leaf: u32) -> SceneData {
    let tree = TileTree::build(city, leaf);
    SceneData::build(
        &SceneInput::new(city, files, synthetic_unit_count(city)),
        tree,
    )
}

fn scene(n: u32, seed: u64, leaf: u32) -> (SyntheticCity, Vec<FileIn>, SceneData) {
    let c = city(n, seed);
    let files = synthetic_input(&c, seed);
    let s = build(&c, &files, leaf);
    (c, files, s)
}

#[test]
fn every_tile_has_one_block_per_module_and_district_part() {
    let (city, _, s) = scene(40_000, 21, 32);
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
            if rep == Rep::Regions {
                // No regions in a synthetic city.
                assert!(s.span(i as u32, rep).is_empty());
                continue;
            }
            assert_eq!(s.span(i as u32, rep).is_empty(), node.buildings.is_empty());
        }
        // A block is no bigger than its tile's bounds and no taller than a
        // building can be.
        let origin = s.anchor_origin(i as u32);
        for blk in s.module_blocks[sn.module_blocks.range()]
            .iter()
            .chain(&s.district_blocks[sn.district_blocks.range()])
        {
            assert!((GHOST_HEIGHT..=40.0).contains(&blk.height), "{blk:?}");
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

/// Every file is in the array of its shape exactly once, and each tile's
/// shape ranges hold exactly the files of the tile: drawing any cut of
/// tiles shows each of its buildings once.
#[test]
fn every_file_is_in_its_shape_array_once() {
    let (city, files, s) = scene(40_000, 22, 32);
    let total: usize = s.buildings.iter().map(Vec::len).sum();
    assert_eq!(total, city.buildings.len());
    let mut seen = vec![false; files.len()];
    for (k, array) in s.buildings.iter().enumerate() {
        for r in array {
            let f = &files[r.file as usize];
            assert_eq!(f.shape.index(), k, "file {} in the wrong array", r.file);
            assert_eq!(r.shape, f.shape as u8);
            assert_eq!(r.flags, f.flags.0);
            assert!(!seen[r.file as usize], "file {} twice", r.file);
            seen[r.file as usize] = true;
        }
    }
    assert!(seen.iter().all(|&x| x));

    let tree = &s.tree;
    for (i, node) in tree.nodes.iter().enumerate() {
        let mut want: Vec<u32> = tree.building_order[node.buildings.range()].to_vec();
        let mut got: Vec<u32> = Vec::new();
        for shape in Shape::ALL {
            let span = s.shape_span(i as u32, shape);
            got.extend(
                s.buildings[shape.index()][span.range()]
                    .iter()
                    .map(|r| r.file),
            );
        }
        want.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, want, "tile {i}");
        // Children's ranges split the parent's, in order, without gaps.
        if !node.is_leaf() {
            for shape in Shape::ALL {
                let parent = s.shape_span(i as u32, shape);
                let mut at = parent.start;
                for c in node.children().range() {
                    let span = s.shape_span(c as u32, shape);
                    assert_eq!(span.start, at, "tile {i} child {c} {shape:?}");
                    at = span.end;
                }
                assert_eq!(at, parent.end);
            }
        }
    }
    // Tiles of one level are in order and touch, empty ones included.
    for level in &tree.levels {
        for shape in Shape::ALL {
            let mut at = 0;
            for n in level.start..level.end {
                let span = s.shape_span(n, shape);
                assert_eq!(span.start, at);
                at = span.end;
            }
            assert_eq!(at as usize, s.buildings[shape.index()].len());
        }
    }
}

#[test]
fn every_shape_is_present_in_the_mix() {
    let (_, _, s) = scene(40_000, 23, 64);
    for shape in Shape::ALL {
        assert!(!s.buildings[shape.index()].is_empty(), "{shape:?}");
    }
    for r in &s.buildings[Shape::Tile.index()] {
        assert_eq!(r.height, FLAT_HEIGHT);
    }
    for r in &s.buildings[Shape::Slab.index()] {
        assert_eq!(r.height, FLAT_HEIGHT);
    }
    for r in &s.buildings[Shape::Ghost.index()] {
        assert_eq!(r.height, GHOST_HEIGHT);
    }
}

/// Merged module blocks average height over the non-ghost buildings only,
/// but still cover the ghosts' plots.
#[test]
fn ghosts_are_left_out_of_block_height() {
    let c = city(20_000, 31);
    let files = synthetic_input(&c, 31);
    let s = build(&c, &files, 64);
    let tree = &s.tree;
    let mut checked = 0;
    for (i, node) in tree.nodes.iter().enumerate() {
        // Module parts in order of first appearance, as the scene builds them.
        let mut order: Vec<u32> = Vec::new();
        let mut parts: BTreeMap<u32, (f64, f64, usize)> = BTreeMap::new();
        for &b in &tree.building_order[node.buildings.range()] {
            let bl = &c.buildings[b as usize];
            let f = &files[b as usize];
            let e = parts.entry(bl.module).or_insert_with(|| {
                order.push(bl.module);
                (0.0, 0.0, 0)
            });
            e.2 += 1;
            if f.shape == Shape::Ghost {
                continue;
            }
            let h = match f.shape {
                Shape::Tile | Shape::Slab => FLAT_HEIGHT,
                _ => bl.height,
            };
            let side = f64::from(bl.bucket) + 1.0;
            let a = (side * (1.0 - 2.0 * f64::from(PLOT_INSET))).powi(2);
            e.0 += a;
            e.1 += a * f64::from(h);
        }
        let blocks = &s.module_blocks[s.nodes[i].module_blocks.range()];
        assert_eq!(blocks.len(), order.len());
        for (blk, m) in blocks.iter().zip(&order) {
            let (area, weighted, _) = parts[m];
            if area == 0.0 {
                assert_eq!(blk.height, GHOST_HEIGHT);
                let g = GHOST_BLOCK_RGB;
                assert_eq!(blk.color, pack_rgba(g[0], g[1], g[2], 255));
            } else {
                let want = weighted / area;
                assert!(
                    (f64::from(blk.height) - want).abs() < 1e-3 * want.max(1.0),
                    "tile {i} module {m}: {} against {want}",
                    blk.height
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn a_city_of_ghosts_is_flat() {
    let c = city(5_000, 4);
    let files: Vec<FileIn> = synthetic_input(&c, 4)
        .into_iter()
        .map(|f| FileIn {
            shape: Shape::Ghost,
            flags: BuildingFlags::UPDATING,
            node: NodeId(7),
            ..f
        })
        .collect();
    let s = build(&c, &files, 64);
    assert_eq!(s.buildings[Shape::Ghost.index()].len(), 5_000);
    for blk in s.module_blocks.iter().chain(&s.district_blocks) {
        assert_eq!(blk.height, GHOST_HEIGHT);
    }
    for b in &s.buildings[Shape::Ghost.index()] {
        assert_eq!(b.flags, BuildingFlags::UPDATING.0);
    }
}

#[test]
fn child_bounds_sit_inside_parent_bounds() {
    let (_, _, s) = scene(30_000, 8, 64);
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
    for b in s.buildings.iter().flatten() {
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

/// A hash of every array and every tile record.
fn scene_hash(s: &SceneData) -> u64 {
    let mut h = DefaultHasher::new();
    for array in &s.buildings {
        array.len().hash(&mut h);
        for b in array {
            for v in [b.local_xy[0], b.local_xy[1], b.footprint, b.height] {
                v.to_bits().hash(&mut h);
            }
            (b.color, b.file, b.flags, b.shape).hash(&mut h);
        }
    }
    for blk in s
        .module_blocks
        .iter()
        .chain(&s.district_blocks)
        .chain(&s.district_plates)
        .chain(&s.module_plates)
    {
        for v in [
            blk.local_xy[0],
            blk.local_xy[1],
            blk.size[0],
            blk.size[1],
            blk.height,
        ] {
            v.to_bits().hash(&mut h);
        }
        blk.color.hash(&mut h);
    }
    s.module_block_plates.hash(&mut h);
    for n in &s.nodes {
        n.anchor.hash(&mut h);
        for sp in n
            .building_spans
            .iter()
            .chain([&n.module_blocks, &n.district_blocks])
        {
            (sp.start, sp.end).hash(&mut h);
        }
    }
    h.finish()
}

#[test]
fn scene_build_is_deterministic() {
    let (_, _, a) = scene(20_000, 5, 64);
    let (_, _, b) = scene(20_000, 5, 64);
    assert_eq!(a.buildings, b.buildings);
    assert_eq!(a.module_blocks, b.module_blocks);
    assert_eq!(a.district_blocks, b.district_blocks);
    assert_eq!(a.nodes, b.nodes);
    assert_eq!(scene_hash(&a), scene_hash(&b));
    let (_, _, c) = scene(20_000, 6, 64);
    assert_ne!(scene_hash(&a), scene_hash(&c));
}

#[test]
fn tiny_cities_build() {
    for n in [0, 1, 5] {
        let (_, _, s) = scene(n, 1, 64);
        assert_eq!(s.buildings.iter().map(Vec::len).sum::<usize>(), n as usize);
        assert_eq!(s.buildings.len(), SHAPE_COUNT);
    }
}

/// Tiles and slabs stay half a unit tall but their colour still follows the
/// lens (SDD 4.1): within one unit, a taller lens value is brighter.
#[test]
fn flat_shapes_take_colour_from_the_lens() {
    let (c, files, s) = scene(40_000, 24, 64);
    for shape in [Shape::Tile, Shape::Slab] {
        let mut by_unit: BTreeMap<u32, Vec<(f32, u32)>> = BTreeMap::new();
        for r in &s.buildings[shape.index()] {
            let f = r.file as usize;
            by_unit
                .entry(files[f].unit)
                .or_default()
                .push((c.buildings[f].height, r.color));
        }
        let mut pairs = 0;
        for list in by_unit.values() {
            let lo = list.iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let hi = list.iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            if hi.0 - lo.0 > 10.0 {
                let sum = |c: u32| {
                    c.to_le_bytes()[..3]
                        .iter()
                        .map(|&v| u32::from(v))
                        .sum::<u32>()
                };
                assert!(sum(hi.1) > sum(lo.1), "{shape:?}: {hi:?} against {lo:?}");
                pairs += 1;
            }
        }
        assert!(
            pairs > 0,
            "{shape:?}: no unit with a spread of lens heights"
        );
    }
}

#[test]
fn every_record_carries_the_pick_word_of_what_it_stands_for() {
    use atlas_scene::pick::{self, PickKind};
    for (n, seed) in [(40_000, 21), (3_000, 5)] {
        let (city, _, s) = scene(n, seed, 32);
        assert_eq!(s.pick_nodes.files, city.building_nodes);
        assert_eq!(s.pick_nodes.modules, city.module_nodes);
        assert_eq!(s.pick_nodes.districts, city.district_nodes);
        assert_eq!(s.pick_nodes.regions, city.region_nodes);
        for list in &s.buildings {
            for r in list {
                assert_eq!(
                    pick::split(pick::word(PickKind::File, r.file)),
                    Some((PickKind::File, r.file))
                );
            }
        }
        let tree = &s.tree;
        for (i, node) in tree.nodes.iter().enumerate() {
            let sn = &s.nodes[i];
            let mut modules = BTreeSet::new();
            let mut districts = BTreeSet::new();
            for &b in &tree.building_order[node.buildings.range()] {
                let m = city.buildings[b as usize].module;
                modules.insert(m);
                districts.insert(city.modules[m as usize].parent);
            }
            let picked = |range: std::ops::Range<usize>, blocks: &[atlas_scene::BlockRecord]| {
                blocks[range]
                    .iter()
                    .map(|b| pick::split(b.pick).expect("a block carries a pick word"))
                    .collect::<BTreeSet<_>>()
            };
            let want_m: BTreeSet<_> = modules.iter().map(|&m| (PickKind::Module, m)).collect();
            let want_d: BTreeSet<_> = districts.iter().map(|&d| (PickKind::District, d)).collect();
            assert_eq!(picked(sn.module_blocks.range(), &s.module_blocks), want_m);
            assert_eq!(
                picked(sn.district_blocks.range(), &s.district_blocks),
                want_d
            );
            for b in &s.region_blocks[sn.region_blocks.range()] {
                let (kind, index) = pick::split(b.pick).expect("region block word");
                match kind {
                    PickKind::Region => assert!((index as usize) < city.regions.len()),
                    PickKind::District => assert!(districts.contains(&index)),
                    other => panic!("region block carries {other:?}"),
                }
            }
        }
        // A module block and its module's plate carry the same word.
        for (b, &p) in s.module_blocks.iter().zip(&s.module_block_plates) {
            assert_eq!(b.pick, s.module_plates[p as usize].pick);
        }
        for (pos, &m) in tree.module_order.iter().enumerate() {
            assert_eq!(s.module_plates[pos].pick, pick::word(PickKind::Module, m));
        }
        for (pos, &d) in tree.district_order.iter().enumerate() {
            assert_eq!(
                s.district_plates[pos].pick,
                pick::word(PickKind::District, d)
            );
        }
        for (r, p) in s.region_plates.iter().enumerate() {
            assert_eq!(p.pick, pick::word(PickKind::Region, r as u32));
        }
    }
}
