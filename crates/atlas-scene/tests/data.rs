//! Scene data layout: every tile has three complete forms of its buildings,
//! in contiguous ranges of its chunk's arrays, with small local positions;
//! buildings sit in the array of their shape, each exactly once.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use atlas_core::NodeId;
use atlas_layout::{SyntheticCity, SyntheticParams, generate};
use atlas_scene::{
    ANCHOR_CELLS, BuildingFlags, FLAT_HEIGHT, FileIn, GHOST_BLOCK_RGB, GHOST_HEIGHT, PLOT_INSET,
    Rep, SceneData, SceneInput, Shape, TOP_CHUNK, pack_rgba, synthetic_input, synthetic_unit_count,
};

use common::{records, tile_files};

fn city(n: u32, seed: u64) -> SyntheticCity {
    generate(&SyntheticParams {
        buildings: n,
        seed,
        ..SyntheticParams::default()
    })
}

fn build(city: &SyntheticCity, files: &[FileIn], leaf: u32) -> SceneData {
    SceneData::build(
        &SceneInput::new(city, files, synthetic_unit_count(city)),
        leaf,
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
    assert!(s.chunks.len() > 1, "{} chunks", s.chunks.len());
    // Per chunk (and the top), ranges follow tile order without gaps.
    let mut next: std::collections::HashMap<u32, (u32, u32)> = Default::default();
    for (i, node) in s.tiles.iter().enumerate() {
        let sn = &s.nodes[i];
        let at = next.entry(sn.chunk).or_insert((0, 0));
        assert_eq!(sn.module_blocks.start, at.0, "tile {i}");
        assert_eq!(sn.district_blocks.start, at.1, "tile {i}");
        *at = (sn.module_blocks.end, sn.district_blocks.end);
        let mut modules = BTreeSet::new();
        let mut districts = BTreeSet::new();
        let files = tile_files(&s, i as u32);
        assert_eq!(files.len(), node.buildings.len() as usize, "tile {i}");
        for &b in &files {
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
            assert_eq!(s.span(i as u32, rep).is_empty(), files.is_empty());
        }
        // A block is no bigger than its tile's bounds and no taller than a
        // building can be.
        let origin = s.anchor_origin(i as u32);
        for blk in s
            .tile_blocks(i as u32, Rep::Modules)
            .iter()
            .chain(&s.tile_blocks(i as u32, Rep::Districts))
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
    for (c, ch) in s.chunks.iter().enumerate() {
        assert_eq!(next[&(c as u32)].0 as usize, ch.module_blocks.len());
        assert_eq!(next[&(c as u32)].1 as usize, ch.district_blocks.len());
    }
    let top = next.get(&TOP_CHUNK).copied().unwrap_or((0, 0));
    assert_eq!(top.0 as usize, s.top.module_blocks.len());
    assert_eq!(top.1 as usize, s.top.district_blocks.len());
}

/// Every file is in the array of its shape exactly once, and each tile's
/// shape ranges hold exactly the files of the tile: drawing any cut of
/// tiles shows each of its buildings once.
#[test]
fn every_file_is_in_its_shape_array_once() {
    let (city, files, s) = scene(40_000, 22, 32);
    assert_eq!(s.building_count(), city.buildings.len());
    let mut seen = vec![false; files.len()];
    for (c, ch) in s.chunks.iter().enumerate() {
        for (k, array) in ch.buildings.iter().enumerate() {
            for r in array {
                let f = &files[r.file as usize];
                assert_eq!(f.shape.index(), k, "file {} in the wrong array", r.file);
                assert_eq!(r.shape, f.shape as u8);
                assert_eq!(r.flags, f.flags.0);
                assert!(!seen[r.file as usize], "file {} twice", r.file);
                seen[r.file as usize] = true;
                // The file's plot origin lies in its chunk's anchor tile.
                let b = &city.buildings[r.file as usize];
                let rect = ch.rect;
                assert!(
                    (rect.col..rect.col + rect.w).contains(&b.col)
                        && (rect.row..rect.row + rect.h).contains(&b.row),
                    "chunk {c}"
                );
            }
        }
    }
    assert!(seen.iter().all(|&x| x));

    for (i, node) in s.tiles.iter().enumerate() {
        let chunk = s.nodes[i].chunk;
        if chunk == TOP_CHUNK {
            for shape in Shape::ALL {
                assert!(s.shape_span(i as u32, shape).is_empty());
            }
            continue;
        }
        let mut want = tile_files(&s, i as u32);
        let mut got: Vec<u32> = Vec::new();
        for shape in Shape::ALL {
            let span = s.shape_span(i as u32, shape);
            got.extend(
                s.buildings(chunk, shape)[span.range()]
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
    // An anchor tile's ranges are its whole chunk.
    for (c, ch) in s.chunks.iter().enumerate() {
        let root = s.nodes.iter().position(|n| n.chunk == c as u32).unwrap() as u32;
        assert_eq!(s.nodes[root as usize].anchor, root);
        for shape in Shape::ALL {
            assert_eq!(
                s.shape_span(root, shape).len() as usize,
                ch.buildings[shape.index()].len()
            );
        }
    }
}

#[test]
fn every_shape_is_present_in_the_mix() {
    let (_, _, s) = scene(40_000, 23, 64);
    for shape in Shape::ALL {
        assert!(records(&s).any(|(_, sh, _)| sh == shape), "{shape:?}");
    }
    for (_, shape, r) in records(&s) {
        match shape {
            Shape::Tile | Shape::Slab => assert_eq!(r.height, FLAT_HEIGHT),
            Shape::Ghost => assert_eq!(r.height, GHOST_HEIGHT),
            _ => {}
        }
    }
}

/// Merged module blocks average height over the non-ghost buildings only,
/// but still cover the ghosts' plots.
#[test]
fn ghosts_are_left_out_of_block_height() {
    let c = city(20_000, 31);
    let files = synthetic_input(&c, 31);
    let s = build(&c, &files, 64);
    let mut checked = 0;
    for i in 0..s.tiles.len() {
        // Module parts in order of first appearance, as the scene builds them.
        let mut order: Vec<u32> = Vec::new();
        let mut parts: BTreeMap<u32, (f64, f64, usize)> = BTreeMap::new();
        for b in tile_files(&s, i as u32) {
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
        let blocks = &s.tile_blocks(i as u32, Rep::Modules);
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
    assert_eq!(
        records(&s).filter(|(_, sh, _)| *sh == Shape::Ghost).count(),
        5_000
    );
    for i in 0..s.tiles.len() as u32 {
        for blk in s
            .tile_blocks(i, Rep::Modules)
            .iter()
            .chain(&s.tile_blocks(i, Rep::Districts))
        {
            assert_eq!(blk.height, GHOST_HEIGHT);
        }
    }
    for (_, _, b) in records(&s) {
        assert_eq!(b.flags, BuildingFlags::UPDATING.0);
    }
}

#[test]
fn child_bounds_sit_inside_parent_bounds() {
    let (_, _, s) = scene(30_000, 8, 64);
    for (i, node) in s.tiles.iter().enumerate() {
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
    for (_, _, b) in records(s) {
        assert!(
            b.local_xy[0].abs() <= limit && b.local_xy[1].abs() <= limit,
            "{b:?}"
        );
    }
    for c in &s.chunks {
        for blk in &c.module_blocks {
            assert!(blk.local_xy[0].abs() <= limit && blk.local_xy[1].abs() <= limit);
        }
    }
}

/// A hash of every array and every tile record.
fn scene_hash(s: &SceneData) -> u64 {
    let mut h = DefaultHasher::new();
    for (_, _, b) in records(s) {
        for v in [b.local_xy[0], b.local_xy[1], b.footprint, b.height] {
            v.to_bits().hash(&mut h);
        }
        (b.color, b.file, b.flags, b.shape).hash(&mut h);
    }
    let blocks = s
        .chunks
        .iter()
        .flat_map(|c| c.module_blocks.iter().chain(&c.district_blocks))
        .chain(s.top.module_blocks.iter())
        .chain(s.top.district_blocks.iter())
        .chain(&s.district_plates)
        .chain(&s.module_plates);
    for blk in blocks {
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
    for c in &s.chunks {
        (c.key, &c.module_block_modules).hash(&mut h);
    }
    for n in &s.nodes {
        (n.anchor, n.chunk).hash(&mut h);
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
    assert_eq!(a.chunks, b.chunks);
    assert_eq!(a.top, b.top);
    assert_eq!(a.nodes, b.nodes);
    assert_eq!(a.tiles, b.tiles);
    assert_eq!(scene_hash(&a), scene_hash(&b));
    let (_, _, c) = scene(20_000, 6, 64);
    assert_ne!(scene_hash(&a), scene_hash(&c));
}

#[test]
fn tiny_cities_build() {
    for n in [0, 1, 5] {
        let (_, _, s) = scene(n, 1, 64);
        assert_eq!(s.building_count(), n as usize);
        assert_eq!(s.chunks.len(), usize::from(n > 0));
        assert!(!s.tiles.is_empty());
    }
}

/// Tiles and slabs stay half a unit tall but their colour still follows the
/// lens (SDD 4.1): within one unit, a taller lens value is brighter.
#[test]
fn flat_shapes_take_colour_from_the_lens() {
    let (c, files, s) = scene(40_000, 24, 64);
    for shape in [Shape::Tile, Shape::Slab] {
        let mut by_unit: BTreeMap<u32, Vec<(f32, u32)>> = BTreeMap::new();
        for (_, _, r) in records(&s).filter(|(_, sh, _)| *sh == shape) {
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
    let (city, _, s) = scene(40_000, 21, 32);
    assert_eq!(s.pick_nodes.files, city.building_nodes);
    assert_eq!(s.pick_nodes.modules, city.module_nodes);
    assert_eq!(s.pick_nodes.districts, city.district_nodes);
    assert_eq!(s.pick_nodes.regions, city.region_nodes);
    for (i, _) in s.tiles.iter().enumerate() {
        let mut modules = BTreeSet::new();
        let mut districts = BTreeSet::new();
        for &b in &tile_files(&s, i as u32) {
            let m = city.buildings[b as usize].module;
            modules.insert(m);
            districts.insert(city.modules[m as usize].parent);
        }
        let picked = |rep: Rep| -> BTreeSet<(PickKind, u32)> {
            s.tile_blocks(i as u32, rep)
                .iter()
                .map(|b| pick::split(b.pick).expect("a block carries a pick word"))
                .collect()
        };
        let want_m: BTreeSet<_> = modules.iter().map(|&m| (PickKind::Module, m)).collect();
        let want_d: BTreeSet<_> = districts.iter().map(|&d| (PickKind::District, d)).collect();
        assert_eq!(picked(Rep::Modules), want_m, "tile {i}");
        assert_eq!(picked(Rep::Districts), want_d, "tile {i}");
        // The modules a tile's blocks stand for, in block order.
        let words: Vec<u32> = s
            .tile_blocks(i as u32, Rep::Modules)
            .iter()
            .map(|b| b.pick)
            .collect();
        let keys: Vec<u32> = s
            .module_block_modules(i as u32)
            .iter()
            .map(|&m| pick::word(PickKind::Module, m))
            .collect();
        assert_eq!(words, keys, "tile {i}");
    }
    for (pos, &m) in s.module_order.iter().enumerate() {
        assert_eq!(s.module_plates[pos].pick, pick::word(PickKind::Module, m));
    }
    for (pos, &d) in s.district_order.iter().enumerate() {
        assert_eq!(
            s.district_plates[pos].pick,
            pick::word(PickKind::District, d)
        );
    }
    for (r, p) in s.region_plates.iter().enumerate() {
        assert_eq!(p.pick, pick::word(PickKind::Region, r as u32));
    }
}
