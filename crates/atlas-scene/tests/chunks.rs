//! Scene chunks (#102): the chunked scene draws exactly what the M0 scene
//! (one array per kind over one tile tree, frozen in `common::m0`) draws, a
//! chunk rebuild equals a full build, and both are deterministic.

mod common;

use std::collections::BTreeMap;

use atlas_layout::{Building, City, SyntheticParams, generate};
use atlas_scene::{
    BatchKind, BlockRecord, Caps, DEFAULT_FRAMES, FileIn, Grid, LodParams, Rep, SceneData,
    SceneInput, Selection, Shape, TOP_CHUNK, View, poses, select, synthetic_input,
    synthetic_unit_count,
};
use common::m0;
use common::{Cam, regions_city};
use glam::DVec2;

fn synthetic(n: u32, seed: u64) -> City {
    generate(&SyntheticParams {
        buildings: n,
        seed,
        ..SyntheticParams::default()
    })
}

struct Both {
    city: City,
    files: Vec<FileIn>,
    new: SceneData,
    old: m0::data::SceneData,
}

fn both(city: City, seed: u64, leaf: u32) -> Both {
    let files = synthetic_input(&city, seed);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let new = SceneData::build(&input, leaf);
    let old = m0::data::SceneData::build(&input, atlas_layout::TileTree::build(&city, leaf));
    Both {
        city,
        files,
        new,
        old,
    }
}

fn close_block(a: &BlockRecord, b: &BlockRecord, what: &str) {
    assert_eq!(a.local_xy, b.local_xy, "{what}: position");
    assert_eq!(a.size, b.size, "{what}: size");
    assert!(
        (a.height - b.height).abs() <= 1e-3 * a.height.abs().max(1.0),
        "{what}: height {} vs {}",
        a.height,
        b.height
    );
    let (x, y) = (a.color.to_le_bytes(), b.color.to_le_bytes());
    for i in 0..4 {
        assert!(x[i].abs_diff(y[i]) <= 1, "{what}: colour {x:?} vs {y:?}");
    }
}

/// Tile by tile, the chunked scene holds the M0 scene's data: the same
/// tiles (bar those that hold no building), bounds, building records and
/// merged blocks. Blocks above the anchor depth are folded from the chunks,
/// in another order: their height may differ by a few parts in 10,000 (f32
/// sums) and their colour by one step; their place does not.
fn assert_same_data(b: &Both) {
    let (new, old) = (&b.new, &b.old);
    assert_eq!(new.anchor_depth, old.anchor_depth);
    assert_eq!(new.root_cells, old.tree.root_cells);
    let mut by_rect = BTreeMap::new();
    for (i, t) in old.tree.nodes.iter().enumerate() {
        by_rect.insert((t.depth, t.rect.col, t.rect.row), i);
    }
    let mut matched = vec![false; old.tree.nodes.len()];
    for (i, t) in new.tiles.iter().enumerate() {
        let &o = by_rect
            .get(&(t.depth, t.rect.col, t.rect.row))
            .unwrap_or_else(|| panic!("tile {i} not in M0"));
        matched[o] = true;
        let (sn, on) = (&new.nodes[i], &old.nodes[o]);
        assert_eq!(sn.bounds, on.bounds, "tile {i}");
        assert_eq!(
            t.buildings.len(),
            old.tree.nodes[o].buildings.len(),
            "tile {i}"
        );
        assert_eq!(
            new.anchor_origin(i as u32),
            old.anchor_origin(o as u32),
            "tile {i}"
        );
        for (rep, ospan, oblocks) in [
            (Rep::Modules, on.module_blocks, &old.module_blocks),
            (Rep::Districts, on.district_blocks, &old.district_blocks),
            (Rep::Regions, on.region_blocks, &old.region_blocks),
        ] {
            let got = &new.tile_blocks(i as u32, rep);
            let want = &oblocks[ospan.range()];
            assert_eq!(got.len(), want.len(), "tile {i} {rep:?}");
            if sn.chunk == TOP_CHUNK {
                for (k, (g, w)) in got.iter().zip(want).enumerate() {
                    close_block(g, w, &format!("tile {i} {rep:?} block {k}"));
                }
            } else {
                // The frozen M0 scene has no pick words (#109): they are
                // checked in `tests/data.rs`, everything else here.
                let unpicked = |b: &[BlockRecord]| -> Vec<BlockRecord> {
                    b.iter().map(|r| BlockRecord { pick: 0, ..*r }).collect()
                };
                assert_eq!(unpicked(got), unpicked(want), "tile {i} {rep:?}");
            }
        }
        if sn.chunk != TOP_CHUNK {
            for shape in Shape::ALL {
                let got = &new.buildings(sn.chunk, shape)[new.shape_span(i as u32, shape).range()];
                let want = &old.buildings[shape.index()][old.shape_span(o as u32, shape).range()];
                assert_eq!(got, want, "tile {i} {shape:?}");
            }
        }
    }
    for (o, m) in matched.iter().enumerate() {
        if !m {
            assert!(
                old.tree.nodes[o].buildings.is_empty(),
                "M0 tile {o} with buildings missing"
            );
        }
    }
    let unpicked = |b: &[BlockRecord]| -> Vec<BlockRecord> {
        b.iter().map(|r| BlockRecord { pick: 0, ..*r }).collect()
    };
    assert_eq!(unpicked(&new.region_plates), old.region_plates);
    assert_eq!(unpicked(&new.district_plates), old.district_plates);
    assert_eq!(unpicked(&new.module_plates), old.module_plates);
    assert_eq!(new.split_modules, old.split_modules);
}

#[test]
fn chunked_data_matches_m0() {
    for (city, seed, leaf) in [
        (synthetic(40_000, 21), 21, 32),
        (synthetic(120_000, 3), 3, 64),
        (synthetic(25_000, 9), 9, 16),
        (regions_city(), 40, 32),
        (regions_city(), 40, 4),
        (synthetic(1, 2), 2, 64),
        (synthetic(0, 2), 2, 64),
    ] {
        let b = both(city, seed, leaf);
        assert_same_data(&b);
    }
    let b = both(synthetic(120_000, 3), 3, 64);
    assert!(b.new.chunks.len() > 4, "{} chunks", b.new.chunks.len());
}

/// Every instance a selection draws, as (kind, world x, world y, size)
/// sorted; plates as (kind, range).
fn drawn(
    batches: impl Iterator<Item = (BatchKind, [f64; 3], (u32, u32))>,
    records: &dyn Fn(BatchKind, [f64; 3], u32) -> Vec<[u64; 4]>,
) -> Vec<(u8, [u64; 4])> {
    let mut out = Vec::new();
    for (kind, origin, (start, end)) in batches {
        let k = match kind {
            BatchKind::Buildings(s) => s as u8,
            BatchKind::ModuleBlocks => 10,
            BatchKind::DistrictBlocks => 11,
            BatchKind::RegionBlocks => 12,
            BatchKind::RegionPlates => 13,
            BatchKind::DistrictPlates => 14,
            BatchKind::ModulePlates => 15,
        };
        for i in start..end {
            for r in records(kind, origin, i) {
                out.push((k, r));
            }
        }
    }
    out.sort_unstable();
    out
}

fn key(x: f64, y: f64, a: f32, b: f32) -> [u64; 4] {
    [
        x.to_bits(),
        y.to_bits(),
        f64::from(a).to_bits(),
        f64::from(b).to_bits(),
    ]
}

fn new_drawn(s: &SceneData, sel: &Selection) -> Vec<(u8, [u64; 4])> {
    let batches: Vec<_> = sel
        .batches
        .iter()
        .chain(&sel.plates)
        .map(|b| (b.kind, b.origin, b.chunk, (b.range.start, b.range.end)))
        .collect();
    let mut out = Vec::new();
    for (kind, origin, chunk, range) in batches {
        let rec = |_: BatchKind, o: [f64; 3], i: u32| -> Vec<[u64; 4]> {
            let blk = |r: &BlockRecord| {
                key(
                    o[0] + f64::from(r.local_xy[0]),
                    o[1] + f64::from(r.local_xy[1]),
                    r.size[0],
                    r.size[1],
                )
            };
            match kind {
                BatchKind::Buildings(shape) => {
                    let c = s.chunk_index(chunk).unwrap() as u32;
                    let r = &s.buildings(c, shape)[i as usize];
                    vec![key(
                        o[0] + f64::from(r.local_xy[0]),
                        o[1] + f64::from(r.local_xy[1]),
                        r.footprint,
                        f32::from_bits(r.file),
                    )]
                }
                BatchKind::RegionPlates => vec![blk(&s.region_plates[i as usize])],
                BatchKind::DistrictPlates => vec![blk(&s.district_plates[i as usize])],
                BatchKind::ModulePlates => vec![blk(&s.module_plates[i as usize])],
                _ => {
                    let k = match kind {
                        BatchKind::ModuleBlocks => 0,
                        BatchKind::DistrictBlocks => 1,
                        _ => 2,
                    };
                    let r = if chunk == TOP_CHUNK {
                        s.top.records(k)[i as usize]
                    } else {
                        let c = &s.chunks[s.chunk_index(chunk).unwrap()];
                        [&c.module_blocks, &c.district_blocks, &c.region_blocks][k][i as usize]
                    };
                    vec![blk(&r)]
                }
            }
        };
        out.extend(drawn(std::iter::once((kind, origin, range)), &rec));
    }
    out.sort_unstable();
    out
}

fn old_drawn(s: &m0::data::SceneData, sel: &m0::select::Selection) -> Vec<(u8, [u64; 4])> {
    let rec = |kind: BatchKind, o: [f64; 3], i: u32| -> Vec<[u64; 4]> {
        let blk = |r: &BlockRecord| {
            key(
                o[0] + f64::from(r.local_xy[0]),
                o[1] + f64::from(r.local_xy[1]),
                r.size[0],
                r.size[1],
            )
        };
        match kind {
            BatchKind::Buildings(shape) => {
                let r = &s.buildings[shape.index()][i as usize];
                vec![key(
                    o[0] + f64::from(r.local_xy[0]),
                    o[1] + f64::from(r.local_xy[1]),
                    r.footprint,
                    f32::from_bits(r.file),
                )]
            }
            BatchKind::RegionPlates => vec![blk(&s.region_plates[i as usize])],
            BatchKind::DistrictPlates => vec![blk(&s.district_plates[i as usize])],
            BatchKind::ModulePlates => vec![blk(&s.module_plates[i as usize])],
            BatchKind::ModuleBlocks => vec![blk(&s.module_blocks[i as usize])],
            BatchKind::DistrictBlocks => vec![blk(&s.district_blocks[i as usize])],
            BatchKind::RegionBlocks => vec![blk(&s.region_blocks[i as usize])],
        }
    };
    let kind = |k: m0::select::BatchKind| match k {
        m0::select::BatchKind::Buildings(s) => BatchKind::Buildings(s),
        m0::select::BatchKind::ModuleBlocks => BatchKind::ModuleBlocks,
        m0::select::BatchKind::DistrictBlocks => BatchKind::DistrictBlocks,
        m0::select::BatchKind::RegionBlocks => BatchKind::RegionBlocks,
        m0::select::BatchKind::RegionPlates => BatchKind::RegionPlates,
        m0::select::BatchKind::DistrictPlates => BatchKind::DistrictPlates,
        m0::select::BatchKind::ModulePlates => BatchKind::ModulePlates,
    };
    drawn(
        sel.batches
            .iter()
            .chain(&sel.plates)
            .map(|b| (kind(b.kind), b.origin, (b.range.start, b.range.end))),
        &rec,
    )
}

/// Over a sequence of views (hysteresis fed back), both scenes draw the
/// same buildings and merged blocks, the chunked one in no more draws;
/// returns the peak draw calls of (new, M0).
fn assert_same_selection(b: &Both, views: &[View], caps: Caps) -> (u32, u32) {
    let lod = LodParams::default();
    let (mut prev_new, mut prev_old) = (None::<Selection>, None::<m0::select::Selection>);
    let (mut peak_new, mut peak_old) = (0, 0);
    for (i, v) in views.iter().enumerate() {
        let sn = select(&b.new, v, caps, &lod, prev_new.as_ref());
        let so = m0::select::select(&b.old, v, caps, &lod, prev_old.as_ref());
        assert!(sn.stats.instances <= caps.instances && sn.stats.draw_calls <= caps.draw_calls);
        assert_eq!(sn.stats.instances, so.stats.instances, "view {i}");
        assert_eq!(sn.stats.buildings, so.stats.buildings, "view {i}");
        assert_eq!(sn.cut.len(), so.cut.len(), "view {i}");
        let split = |v: Vec<(u8, [u64; 4])>| -> (Vec<_>, Vec<_>) {
            v.into_iter().partition(|&(k, _)| k < 13)
        };
        let (dn, pn) = split(new_drawn(&b.new, &sn));
        let (dold, pold) = split(old_drawn(&b.old, &so));
        assert!(
            dn == dold,
            "view {i}: {} instances vs {}",
            dn.len(),
            dold.len()
        );
        // A chunk's blocks of neighbouring levels sit next to each other in
        // its own arrays, so some merge into one draw where M0 needed two.
        // Never more draws; with draws to spare, module plate runs are
        // filled in less, so plates are a subset of M0's.
        assert!(
            sn.stats.draw_calls <= so.stats.draw_calls,
            "view {i}: {} draws vs {}",
            sn.stats.draw_calls,
            so.stats.draw_calls
        );
        if sn.stats.draw_calls == so.stats.draw_calls {
            assert!(pn == pold, "view {i}: plates");
        } else {
            let old: std::collections::BTreeSet<_> = pold.iter().collect();
            assert!(pn.iter().all(|p| old.contains(p)), "view {i}: plates");
        }
        peak_new = peak_new.max(sn.stats.draw_calls);
        peak_old = peak_old.max(so.stats.draw_calls);
        prev_new = Some(sn);
        prev_old = Some(so);
    }
    (peak_new, peak_old)
}

fn path_views(extent: (u32, u32), frames: u32) -> Vec<View> {
    poses(extent, frames)
        .into_iter()
        .map(|p| Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt).view())
        .collect()
}

#[test]
fn chunked_selection_draws_what_m0_draws() {
    for (city, seed, leaf) in [
        (synthetic(120_000, 3), 3, 64),
        (synthetic(40_000, 21), 21, 32),
        (regions_city(), 40, 32),
    ] {
        let b = both(city, seed, leaf);
        let mut views = path_views(b.city.extent, 900);
        views.extend(
            common::poses(b.city.extent, 300, seed)
                .into_iter()
                .map(|(_, c)| c.view()),
        );
        let (pn, po) = assert_same_selection(&b, &views, Caps::default());
        assert!(pn <= po);
        // Tight caps take the other branches.
        let caps = Caps {
            instances: 600,
            draw_calls: 24,
        };
        assert_same_selection(&b, &views, caps);
    }
}

/// The acceptance check at full size: over the scripted path and a sweep of
/// poses on the 1,000,000-building city, the chunked selection draws
/// exactly the M0 instances within the caps, and the peak draw calls are
/// printed against M0's. Run with
/// `cargo test --release -p atlas-scene --test chunks -- --ignored --nocapture`.
#[test]
#[ignore = "1,000,000 buildings: run on demand in release"]
fn chunked_selection_matches_m0_at_a_million() {
    let city = synthetic(1_000_000, SyntheticParams::default().seed);
    let b = both(city, SyntheticParams::default().seed, common::LEAF_CELLS);
    assert_same_data(&b);
    let path = path_views(b.city.extent, DEFAULT_FRAMES);
    let sweep: Vec<View> = common::poses(b.city.extent, 2_000, 7)
        .into_iter()
        .map(|(_, c)| c.view())
        .collect();
    let (pn, po) = assert_same_selection(&b, &path, Caps::default());
    let (sn, so) = assert_same_selection(&b, &sweep, Caps::default());
    println!(
        "1,000,000 buildings, {} chunks: scripted path peak draw calls {pn} (M0 {po}); sweep peak {sn} (M0 {so})",
        b.new.chunks.len()
    );
}

/// Anchor keys of the files that differ between two cities.
fn dirty(old: &City, new: &City, of: &[FileIn], nf: &[FileIn], leaf: u32) -> Vec<u32> {
    let (go, gn) = (Grid::of(old, leaf), Grid::of(new, leaf));
    let mut out = Vec::new();
    for i in 0..old.buildings.len().max(new.buildings.len()) {
        let (a, b) = (old.buildings.get(i), new.buildings.get(i));
        if a != b || of.get(i) != nf.get(i) {
            if let Some(a) = a {
                out.push(go.anchor_key(a.col, a.row));
            }
            if let Some(b) = b {
                out.push(gn.anchor_key(b.col, b.row));
            }
        }
    }
    out
}

fn assert_same_scene(a: &SceneData, b: &SceneData) {
    assert_eq!(a.chunks.len(), b.chunks.len());
    for (x, y) in a.chunks.iter().zip(&b.chunks) {
        assert!(**x == **y, "chunk {} differs", x.key);
    }
    assert_eq!(a.tiles, b.tiles);
    assert_eq!(a.nodes, b.nodes);
    assert_eq!(a.top, b.top);
    assert_eq!(a.module_plates, b.module_plates);
    assert_eq!(a.district_plates, b.district_plates);
    assert_eq!(a.plate_of, b.plate_of);
    assert_eq!(a.split_modules, b.split_modules);
}

#[test]
fn a_chunk_rebuild_equals_a_full_build() {
    let leaf = 64;
    let city = synthetic(120_000, 5);
    let files = synthetic_input(&city, 5);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let base = SceneData::build(&input, leaf);
    let grid = Grid::of(&city, leaf);
    assert!(base.chunks.len() > 4);

    // Edits: heights, a shape and flags, a move into another anchor, a file
    // appended, a file removed from the end.
    let mut edits: Vec<(City, Vec<FileIn>)> = Vec::new();
    let mut c = city.clone();
    for i in [3usize, 50_000, 119_999] {
        c.buildings[i].height = 33.0;
    }
    edits.push((c, files.clone()));
    let mut f = files.clone();
    f[7].shape = Shape::Ghost;
    f[8].flags = atlas_scene::BuildingFlags::VERY_LARGE;
    edits.push((city.clone(), f));
    let mut c = city.clone();
    let far = c
        .buildings
        .iter()
        .position(|b| {
            grid.anchor_key(b.col, b.row) != grid.anchor_key(c.buildings[0].col, c.buildings[0].row)
        })
        .unwrap();
    let to = c.buildings[far];
    c.buildings[0] = Building {
        col: to.col,
        row: to.row,
        ..c.buildings[0]
    };
    edits.push((c, files.clone()));
    let mut c = city.clone();
    let mut f = files.clone();
    c.buildings.push(Building {
        height: 12.0,
        ..c.buildings[100]
    });
    f.push(files[100]);
    edits.push((c, f));
    let mut c = city.clone();
    let mut f = files.clone();
    c.buildings.pop();
    f.pop();
    edits.push((c, f));

    for (k, (c, f)) in edits.iter().enumerate() {
        let input = SceneInput::new(c, f, synthetic_unit_count(c));
        let d = dirty(&city, c, &files, f, leaf);
        assert!(!d.is_empty(), "edit {k}");
        let rebuilt = base.rebuild(&input, &d, false).expect("same grid");
        let full = SceneData::build(&input, leaf);
        assert_same_scene(&rebuilt, &full);
        // Chunks not touched are shared, not copied.
        let shared = rebuilt
            .chunks
            .iter()
            .filter(|c| base.chunks.iter().any(|b| std::sync::Arc::ptr_eq(b, c)))
            .count();
        assert!(shared + d.len() >= rebuilt.chunks.len(), "edit {k}");
        assert!(shared > 0, "edit {k}");
    }

    // Rebuilding nothing gives the same scene; a grown root refuses.
    let same = base.rebuild(&input, &[], false).unwrap();
    assert_same_scene(&same, &base);
    let mut big = city.clone();
    big.extent = (grid.root_cells * 2, 10);
    let input = SceneInput::new(&big, &files, synthetic_unit_count(&big));
    assert!(base.rebuild(&input, &[], true).is_none());
}

#[test]
fn chunked_build_is_deterministic() {
    let a = both(synthetic(60_000, 8), 8, 64);
    let b = both(synthetic(60_000, 8), 8, 64);
    assert_same_scene(&a.new, &b.new);
    assert_eq!(a.files, b.files);
}

/// `select` time per frame against M0's, like with like in one process:
/// the same 1,000,000-building city and 2,000 poses, hysteresis fed back,
/// the two run alternately pose by pose. Run with
/// `cargo test --release -p atlas-scene --test chunks select_time -- --ignored --nocapture`.
#[test]
#[ignore = "timing: run on demand in release"]
fn select_time_against_m0() {
    use std::time::Instant;
    let city = synthetic(1_000_000, SyntheticParams::default().seed);
    let b = both(city, SyntheticParams::default().seed, common::LEAF_CELLS);
    let lod = LodParams::default();
    let mut views: Vec<View> = common::poses(b.city.extent, 2_000, 77)
        .into_iter()
        .map(|(_, c)| c.view())
        .collect();
    views.extend(path_views(b.city.extent, DEFAULT_FRAMES));
    let (mut tn, mut to) = (Vec::new(), Vec::new());
    let (mut pn, mut po) = (None::<Selection>, None::<m0::select::Selection>);
    for round in 0..2 {
        for v in &views {
            let t = Instant::now();
            let s = select(&b.new, v, Caps::default(), &lod, pn.as_ref());
            let dn = t.elapsed().as_secs_f64() * 1e3;
            let t = Instant::now();
            let o = m0::select::select(&b.old, v, Caps::default(), &lod, po.as_ref());
            let d0 = t.elapsed().as_secs_f64() * 1e3;
            if round == 1 {
                tn.push(dn);
                to.push(d0);
            }
            pn = Some(s);
            po = Some(o);
        }
    }
    let stats = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (mean, v[v.len() / 2], v[v.len() * 99 / 100])
    };
    let (mn, mdn, pn99) = stats(&mut tn);
    let (mo, mdo, po99) = stats(&mut to);
    println!(
        "select over {} views, 1,000,000 buildings: chunked mean {mn:.3} ms, median {mdn:.3}, p99 {pn99:.3}; M0 mean {mo:.3} ms, median {mdo:.3}, p99 {po99:.3}; ratio {:.3}",
        tn.len(),
        mn / mo
    );
}

/// What one array per kind (M0) held at 1,000,000 buildings: 13 arrays,
/// and their bytes (40 per building, 36 per block or plate).
#[test]
#[ignore = "measurement; run on demand"]
fn m0_arrays_at_a_million() {
    let city = synthetic(1_000_000, 21);
    let b = both(city, 21, common::LEAF_CELLS);
    let o = &b.old;
    let blocks = o.module_blocks.len()
        + o.district_blocks.len()
        + o.region_blocks.len()
        + o.district_plates.len()
        + o.module_plates.len()
        + o.region_plates.len();
    let bytes = o.buildings.iter().map(Vec::len).sum::<usize>() * 40 + blocks * 36;
    let non_empty = o.buildings.iter().filter(|v| !v.is_empty()).count()
        + [
            o.module_blocks.len(),
            o.district_blocks.len(),
            o.region_blocks.len(),
            o.district_plates.len(),
            o.module_plates.len(),
            o.region_plates.len(),
        ]
        .iter()
        .filter(|&&n| n > 0)
        .count();
    println!(
        "M0 at 1,000,000 buildings: {non_empty} non-empty arrays, {:.1} MB",
        bytes as f64 / 1e6
    );
}
