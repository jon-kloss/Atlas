//! Lenses over a scene: set layout, aggregation, determinism, and the cost of
//! a set for 1,000,000 files.

mod common;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use atlas_layout::{SyntheticCity, SyntheticParams, TileTree, generate};
use atlas_scene::{
    ColourSource, DISTRICT_COLOURS, FLAT_HEIGHT, FileIn, GHOST_HEIGHT, LensError, LensId, LensPlan,
    LensValues, PLOT_INSET, SceneData, SceneInput, Shape, ThemeRamps, build_lens_set, height_for,
    legend, p99, pack_rgba, synthetic_input, synthetic_unit_count,
};

fn setup(n: u32, seed: u64) -> (SyntheticCity, Vec<FileIn>) {
    let c = generate(&SyntheticParams {
        buildings: n,
        seed,
        ..SyntheticParams::default()
    });
    let f = synthetic_input(&c, seed);
    (c, f)
}

fn lines(n: usize, seed: u64) -> Vec<f32> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((s >> 33) % 5000) as f32
        })
        .collect()
}

fn colour_hash(set: &atlas_scene::LensSet) -> u64 {
    let mut h = DefaultHasher::new();
    for b in &set.buildings {
        b.iter().for_each(|x| x.1.hash(&mut h));
    }
    set.module_blocks.iter().for_each(|x| x.1.hash(&mut h));
    set.district_blocks.iter().for_each(|x| x.1.hash(&mut h));
    h.finish()
}

#[test]
fn set_matches_scene_layout_and_aggregation_is_a_brute_force_mean() {
    let (city, files) = setup(20_000, 5);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, 64));
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 1);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let set = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT).unwrap();
    for s in 0..atlas_scene::SHAPE_COUNT {
        assert_eq!(set.buildings[s].len(), data.buildings[s].len());
    }
    assert_eq!(set.module_blocks.len(), data.module_blocks.len());
    assert_eq!(set.district_blocks.len(), data.district_blocks.len());

    // Flat shapes and ghosts.
    for s in [Shape::Tile, Shape::Slab] {
        assert!(set.buildings[s.index()].iter().all(|b| b.0 == FLAT_HEIGHT));
    }
    assert!(
        set.buildings[Shape::Ghost.index()]
            .iter()
            .all(|b| b.0 == GHOST_HEIGHT)
    );
    // Tower heights follow the formula.
    let p = p99(&files
        .iter()
        .zip(&vals)
        .filter(|(f, _)| f.shape != Shape::Ghost)
        .map(|(_, &v)| v)
        .collect::<Vec<_>>());
    for (rec, got) in data.buildings[0].iter().zip(&set.buildings[0]) {
        let want = height_for(vals[rec.file as usize], p, Shape::Tower);
        assert!((got.0 - want).abs() < 1e-4);
    }

    // Brute force: every tile's merged module block is the area-weighted mean
    // of its buildings of that module, in first-seen order.
    let side = |file: usize| f32::from(city.buildings[file].bucket) + 1.0;
    let area = |file: usize| (side(file) * (1.0 - 2.0 * PLOT_INSET)).powi(2);
    let by_file: Vec<(f32, u32)> = {
        let mut v = vec![(0.0, 0); files.len()];
        for s in 0..atlas_scene::SHAPE_COUNT {
            for (rec, got) in data.buildings[s].iter().zip(&set.buildings[s]) {
                v[rec.file as usize] = *got;
            }
        }
        v
    };
    let mut k = 0;
    for node in &data.tree.nodes {
        let mut order: Vec<u32> = Vec::new();
        for pos in node.buildings.range() {
            let m = city.buildings[data.tree.building_order[pos] as usize].module;
            if !order.contains(&m) {
                order.push(m);
            }
        }
        for m in order {
            let (mut a, mut h, mut c) = (0.0f32, 0.0f32, [0.0f32; 3]);
            for pos in node.buildings.range() {
                let f = data.tree.building_order[pos] as usize;
                if city.buildings[f].module != m || files[f].shape == Shape::Ghost {
                    continue;
                }
                let (bh, bc) = by_file[f];
                a += area(f);
                h += bh * area(f);
                for (i, byte) in bc.to_le_bytes()[..3].iter().enumerate() {
                    c[i] += f32::from(*byte) * area(f);
                }
            }
            let (gh, gc) = set.module_blocks[k];
            if a > 0.0 {
                assert!((gh - h / a).abs() < 1e-3 * (1.0 + gh), "block {k}");
                let want = pack_rgba(
                    (c[0] / a).round() as u8,
                    (c[1] / a).round() as u8,
                    (c[2] / a).round() as u8,
                    255,
                );
                for (x, y) in gc.to_le_bytes().iter().zip(want.to_le_bytes()) {
                    assert!(x.abs_diff(y) <= 1, "block {k} colour");
                }
            } else {
                assert_eq!(gh, GHOST_HEIGHT);
            }
            k += 1;
        }
    }
    assert_eq!(k, set.module_blocks.len());
}

#[test]
fn builds_are_identical_in_colour() {
    let (city, files) = setup(20_000, 6);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, 64));
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 2);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let a = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::BLUEPRINT).unwrap();
    let b = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::BLUEPRINT).unwrap();
    assert_eq!(colour_hash(&a), colour_hash(&b));
    for (x, y) in a.module_blocks.iter().zip(&b.module_blocks) {
        assert!((x.0 - y.0).abs() < 1e-5);
    }
}

#[test]
fn structure_with_zero_reach_is_flat_and_coloured_by_unit() {
    let (city, files) = setup(20_000, 7);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, 64));
    let plan = LensPlan::new(&input, &data);
    let reach = vec![0.0; files.len()];
    // Make unit indices run past eight so the reused colours appear.
    let units: Vec<u32> = (0..files.len() as u32).map(|i| i % 20).collect();
    let lens = LensValues {
        height: &reach,
        colour: ColourSource::Category(&units),
    };
    let set = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT).unwrap();
    for b in &set.buildings[Shape::Tower.index()] {
        assert_eq!(b.0, 1.0);
    }
    for (rec, got) in data.buildings[Shape::Tower.index()]
        .iter()
        .zip(&set.buildings[Shape::Tower.index()])
    {
        let u = units[rec.file as usize] as usize;
        if u < 8 {
            let c = DISTRICT_COLOURS[u];
            assert_eq!(got.1, pack_rgba(c[0], c[1], c[2], 255));
        } else {
            // Units 8..16 and 16..20 reuse the set, reduced.
            let c = DISTRICT_COLOURS[u % 8];
            assert_ne!(got.1, pack_rgba(c[0], c[1], c[2], 255));
        }
    }
    // Unit 8 and unit 16 share a colour; 0 and 8 do not.
    let colour_of = |u: u32| {
        let i = units.iter().position(|&x| x == u).unwrap();
        let k = data.buildings[0].iter().position(|r| r.file as usize == i);
        k.map(|k| set.buildings[0][k].1)
    };
    if let (Some(a), Some(b)) = (colour_of(8), colour_of(16)) {
        assert_eq!(a, b);
    }
    let l = legend(LensId::Structure, &input, &lens, ThemeRamps::NIGHT).unwrap();
    assert_eq!(l.height_unit, "files that depend on it");
    assert!(l.note.is_some());
}

#[test]
fn length_mismatch_is_an_error() {
    let (city, files) = setup(1000, 8);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, 64));
    let plan = LensPlan::new(&input, &data);
    let short = vec![1.0; 3];
    let lens = LensValues {
        height: &short,
        colour: ColourSource::Sequential(&short),
    };
    assert!(matches!(
        build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT),
        Err(LensError::LengthMismatch { .. })
    ));
}

#[test]
fn size_legend_uses_real_units() {
    let (city, files) = setup(5000, 9);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let vals = lines(files.len(), 3);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let l = legend(LensId::Size, &input, &lens, ThemeRamps::NIGHT).unwrap();
    assert_eq!(l.height_unit, "lines");
    assert!(l.min <= l.p99 && l.p99 <= l.max);
    assert!(matches!(
        l.colour,
        atlas_scene::LegendScale::Sequential { unit: "lines", .. }
    ));
}

/// Cost of a set for 1,000,000 files. Run in release:
/// `cargo test --release -p atlas-scene --test lens -- --ignored --nocapture`
#[test]
#[ignore = "timing: run in release"]
fn million_file_set_time() {
    let (city, files) = setup(1_000_000, SyntheticParams::default().seed);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, common::LEAF_CELLS));
    let t = Instant::now();
    let plan = LensPlan::new(&input, &data);
    println!(
        "lens plan for 1,000,000 files: {} ms (once per scene)",
        t.elapsed().as_millis()
    );
    let vals = lines(files.len(), 4);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let mut best = u128::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        let set = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT).unwrap();
        best = best.min(t.elapsed().as_millis());
        assert_eq!(set.buildings.iter().map(Vec::len).sum::<usize>(), 1_000_000);
    }
    println!("lens set for 1,000,000 files: best of 5 = {best} ms");
}

#[test]
fn separate_equal_colour_array_matches_the_shared_path() {
    let (city, files) = setup(20_000, 11);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, TileTree::build(&city, 64));
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 5);
    let copy = vals.clone();
    let shared = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let separate = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&copy),
    };
    let a = build_lens_set(&input, &plan, &data, &shared, ThemeRamps::NIGHT).unwrap();
    let b = build_lens_set(&input, &plan, &data, &separate, ThemeRamps::NIGHT).unwrap();
    assert_eq!(a, b);
}

#[test]
fn plan_from_another_scene_is_an_error() {
    let (c1, f1) = setup(5000, 12);
    let (c2, f2) = setup(8000, 13);
    let i1 = SceneInput::new(&c1, &f1, synthetic_unit_count(&c1));
    let i2 = SceneInput::new(&c2, &f2, synthetic_unit_count(&c2));
    let d2 = SceneData::build(&i2, TileTree::build(&c2, 64));
    let old = LensPlan::new(&i1, &SceneData::build(&i1, TileTree::build(&c1, 64)));
    let vals = lines(f2.len(), 6);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    assert!(matches!(
        build_lens_set(&i2, &old, &d2, &lens, ThemeRamps::NIGHT),
        Err(LensError::LengthMismatch { .. })
    ));
}
