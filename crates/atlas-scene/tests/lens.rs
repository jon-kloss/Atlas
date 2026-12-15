//! Lenses over a scene: set layout, aggregation, determinism, and the cost of
//! a set for 1,000,000 files.

mod common;

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use atlas_layout::{SyntheticCity, SyntheticParams, generate};
use atlas_scene::lens::defs::{CYCLE_CLASSES, UNUSED_CLASSES};
use atlas_scene::{
    BuildingRecord, ColourSource, DISTRICT_COLOURS, FLAT_HEIGHT, FileIn, GHOST_HEIGHT, LensError,
    LensId, LensPlan, LensSet, LensValues, PLOT_INSET, Reuse, SceneData, SceneInput, Shape,
    TOP_CHUNK, ThemeRamps, build_lens_set, height_for, legend, p99, pack_rgba, rebuild_lens_set,
    synthetic_input, synthetic_unit_count,
};
use atlas_scene::{LegendScale, dim_colour, rebuild_lens_set_lit};

/// Every building record of `shape` with its lens values, chunk by chunk.
fn pairs(data: &SceneData, set: &LensSet, shape: Shape) -> Vec<(BuildingRecord, (f32, u32))> {
    data.chunks
        .iter()
        .zip(&set.chunks)
        .flat_map(|(c, l)| {
            c.buildings[shape.index()]
                .iter()
                .copied()
                .zip(l.buildings[shape.index()].iter().copied())
        })
        .collect()
}

/// The lens values of a tile's module blocks.
fn module_values(data: &SceneData, set: &LensSet, node: u32) -> Vec<(f32, u32)> {
    let n = &data.nodes[node as usize];
    if n.chunk == TOP_CHUNK {
        set.top
            .module_blocks
            .range(n.module_blocks.range())
            .copied()
            .collect()
    } else {
        set.chunks[n.chunk as usize].module_blocks[n.module_blocks.range()].to_vec()
    }
}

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
    for c in &set.chunks {
        for b in &c.buildings {
            b.iter().for_each(|x| x.1.hash(&mut h));
        }
        c.module_blocks.iter().for_each(|x| x.1.hash(&mut h));
        c.district_blocks.iter().for_each(|x| x.1.hash(&mut h));
    }
    set.top.module_blocks.iter().for_each(|x| x.1.hash(&mut h));
    set.top
        .district_blocks
        .iter()
        .for_each(|x| x.1.hash(&mut h));
    h.finish()
}

#[test]
fn set_matches_scene_layout_and_aggregation_is_a_brute_force_mean() {
    let (city, files) = setup(20_000, 5);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 1);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let set = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT).unwrap();
    assert_eq!(set.chunks.len(), data.chunks.len());
    for (c, l) in data.chunks.iter().zip(&set.chunks) {
        assert_eq!(c.key, l.key);
        for s in 0..atlas_scene::SHAPE_COUNT {
            assert_eq!(l.buildings[s].len(), c.buildings[s].len());
        }
        assert_eq!(l.module_blocks.len(), c.module_blocks.len());
        assert_eq!(l.district_blocks.len(), c.district_blocks.len());
    }
    assert_eq!(set.top.module_blocks.len(), data.top.module_blocks.len());
    assert_eq!(
        set.top.district_blocks.len(),
        data.top.district_blocks.len()
    );

    // Flat shapes and ghosts.
    for s in [Shape::Tile, Shape::Slab] {
        assert!(pairs(&data, &set, s).iter().all(|b| b.1.0 == FLAT_HEIGHT));
    }
    assert!(
        pairs(&data, &set, Shape::Ghost)
            .iter()
            .all(|b| b.1.0 == GHOST_HEIGHT)
    );
    // Tower heights follow the formula.
    let p = p99(&files
        .iter()
        .zip(&vals)
        .filter(|(f, _)| f.shape != Shape::Ghost)
        .map(|(_, &v)| v)
        .collect::<Vec<_>>());
    for (rec, got) in pairs(&data, &set, Shape::Tower) {
        let want = height_for(vals[rec.id as usize], p, Shape::Tower);
        assert!((got.0 - want).abs() < 1e-4);
    }

    // Brute force: every tile's merged module block is the area-weighted mean
    // of its buildings of that module, in first-seen order.
    let side = |file: usize| f32::from(city.buildings[file].bucket) + 1.0;
    let area = |file: usize| (side(file) * (1.0 - 2.0 * PLOT_INSET)).powi(2);
    let by_file: Vec<(f32, u32)> = {
        let mut v = vec![(0.0, 0); files.len()];
        for s in Shape::ALL {
            for (rec, got) in pairs(&data, &set, s) {
                v[rec.id as usize] = got;
            }
        }
        v
    };
    let mut k = 0;
    for node in 0..data.tiles.len() as u32 {
        let tile = common::tile_files(&data, node);
        let mut order: Vec<u32> = Vec::new();
        for &f in &tile {
            let m = city.buildings[f as usize].module;
            if !order.contains(&m) {
                order.push(m);
            }
        }
        let got = module_values(&data, &set, node);
        assert_eq!(got.len(), order.len());
        for (j, m) in order.into_iter().enumerate() {
            let (mut a, mut h, mut c) = (0.0f32, 0.0f32, [0.0f32; 3]);
            for &f in &tile {
                let f = f as usize;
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
            let (gh, gc) = got[j];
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
    let total: usize = set.top.module_blocks.len()
        + set
            .chunks
            .iter()
            .map(|c| c.module_blocks.len())
            .sum::<usize>();
    assert_eq!(k, total);
}

#[test]
fn builds_are_identical_in_colour() {
    let (city, files) = setup(20_000, 6);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 2);
    let lens = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let a = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::BLUEPRINT).unwrap();
    let b = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::BLUEPRINT).unwrap();
    assert_eq!(colour_hash(&a), colour_hash(&b));
    assert_eq!(a, b);
}

#[test]
fn structure_with_zero_reach_is_flat_and_coloured_by_unit() {
    let (city, files) = setup(20_000, 7);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let reach = vec![0.0; files.len()];
    // Make unit indices run past eight so the reused colours appear.
    let units: Vec<u32> = (0..files.len() as u32).map(|i| i % 20).collect();
    let lens = LensValues {
        height: &reach,
        colour: ColourSource::Category(&units),
    };
    let set = build_lens_set(&input, &plan, &data, &lens, ThemeRamps::NIGHT).unwrap();
    let towers = pairs(&data, &set, Shape::Tower);
    for (_, b) in &towers {
        assert_eq!(b.0, 1.0);
    }
    for (rec, got) in &towers {
        let u = units[rec.id as usize] as usize;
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
        towers
            .iter()
            .find(|(r, _)| r.id as usize == i)
            .map(|(_, v)| v.1)
    };
    if let (Some(a), Some(b)) = (colour_of(8), colour_of(16)) {
        assert_eq!(a, b);
    }
    let l = legend(LensId::Structure, &input, &lens, ThemeRamps::NIGHT).unwrap();
    assert_eq!(l.height_unit, "files that depend on it");
    // Reach arrives with the connections (#444): no "flat for now" note.
    assert!(l.note.is_none());
}

fn pack(c: [u8; 3]) -> u32 {
    pack_rgba(c[0], c[1], c[2], 255)
}

/// Unused classes: every file takes its class's colour, the quiet class
/// the theme's quiet colour; a class past the list counts as the first; the
/// legend counts files per class with ghosts left out (#444).
#[test]
fn class_lens_colours_and_counts_each_class() {
    let (city, files) = setup(6000, 21);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let class: Vec<u8> = (0..files.len()).map(|i| (i % 7) as u8).collect();
    let height: Vec<f32> = class.iter().map(|&k| f32::from(k) * 10.0).collect();
    let lens = LensValues {
        height: &height,
        colour: ColourSource::Classes(&class, &UNUSED_CLASSES),
    };
    for ramps in [ThemeRamps::NIGHT, ThemeRamps::BLUEPRINT] {
        let set = build_lens_set(&input, &plan, &data, &lens, ramps).unwrap();
        let want = |k: u8| {
            let k = if usize::from(k) < UNUSED_CLASSES.len() {
                k
            } else {
                0
            };
            pack(UNUSED_CLASSES[usize::from(k)].colour.rgb(ramps))
        };
        let towers = pairs(&data, &set, Shape::Tower);
        assert!(!towers.is_empty());
        for (r, (_, c)) in &towers {
            assert_eq!(*c, want(class[r.id as usize]), "file {}", r.id);
        }
        assert!(towers.iter().any(|(_, (_, c))| *c == pack(ramps.low)));
        assert!(
            towers
                .iter()
                .any(|(_, (_, c))| *c == pack(UNUSED_CLASSES[2].colour.rgb(ramps)))
        );
    }
    let l = legend(LensId::Unused, &input, &lens, ThemeRamps::NIGHT).unwrap();
    let LegendScale::Classes(classes) = &l.colour else {
        panic!("{:?}", l.colour)
    };
    let names: Vec<_> = classes.iter().map(|c| c.name).collect();
    assert_eq!(names, ["In use", "Possibly unused", "Unused"]);
    let counted = files.iter().filter(|f| f.shape != Shape::Ghost).count();
    assert_eq!(
        classes.iter().map(|c| c.files as usize).sum::<usize>(),
        counted
    );
    let mut want = [0u32; 3];
    for (f, &k) in files.iter().zip(&class) {
        if f.shape != Shape::Ghost {
            want[if k < 3 { usize::from(k) } else { 0 }] += 1;
        }
    }
    assert_eq!(classes.iter().map(|c| c.files).collect::<Vec<_>>(), want);
    assert_eq!(l.note, Some("Provisional until entry points exist (M3)."));
    assert_eq!(l.height_unit, "lines that could be removed");
}

/// The two-hue ramp: value 0 takes the good end, the 99th percentile and
/// above the bad end, and the legend says so in real units (#444).
#[test]
fn two_hue_lens_runs_from_the_good_end_to_the_bad_end() {
    let (city, files) = setup(6000, 22);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let fan_in = lines(files.len(), 4);
    let fan_out: Vec<f32> = (0..files.len()).map(|i| (i % 50) as f32).collect();
    let lens = LensValues {
        height: &fan_in,
        colour: ColourSource::TwoHue(&fan_out),
    };
    let ramps = ThemeRamps::NIGHT;
    let set = build_lens_set(&input, &plan, &data, &lens, ramps).unwrap();
    let (_, p_c) = set.percentiles();
    for (r, (h, c)) in pairs(&data, &set, Shape::Tower) {
        let v = fan_out[r.id as usize];
        if v == 0.0 {
            assert_eq!(c, pack(ramps.two_low));
        } else if v >= p_c {
            assert_eq!(c, pack(ramps.two_high));
        }
        let want = height_for(fan_in[r.id as usize], set.percentiles().0, Shape::Tower);
        assert!((h - want).abs() < 1e-3);
    }
    let l = legend(LensId::Dependencies, &input, &lens, ramps).unwrap();
    match l.colour {
        LegendScale::TwoHue {
            unit,
            min,
            max,
            low,
            high,
            ..
        } => {
            assert_eq!(unit, "files it depends on");
            assert_eq!((min, max), (0.0, 49.0));
            assert_eq!((low, high), (ramps.two_low, ramps.two_high));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(l.height_unit, "files that depend on it");
}

/// A highlight set dims the files outside it to their class colour's dimmed
/// form, keeps the lit ones, and a set of one class scale is never reused
/// for another scale with the same values (#348 through the table, #444).
#[test]
fn classes_dim_outside_a_highlight_and_are_not_reused_across_scales() {
    let (city, files) = setup(4000, 23);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    let plan = LensPlan::new(&input, &data);
    let class: Vec<u8> = (0..files.len()).map(|i| u8::from(i % 3 == 0)).collect();
    let height = vec![3.0f32; files.len()];
    let lit: Vec<bool> = (0..files.len()).map(|i| i % 2 == 0).collect();
    let ramps = ThemeRamps::NIGHT;
    let cycles = LensValues {
        height: &height,
        colour: ColourSource::Classes(&class, &CYCLE_CLASSES),
    };
    let set = rebuild_lens_set_lit(
        Reuse::default(),
        &input,
        &plan,
        &data,
        &cycles,
        Some(&lit),
        ramps,
    )
    .unwrap();
    for (r, (_, c)) in pairs(&data, &set, Shape::Tower) {
        let i = r.id as usize;
        let rgb = CYCLE_CLASSES[usize::from(class[i])].colour.rgb(ramps);
        let want = if lit[i] {
            rgb
        } else {
            dim_colour(rgb, ramps.ground)
        };
        assert_eq!(c, pack(want), "file {i}");
    }
    // Same values and percentiles, other classes: built afresh.
    let plain = build_lens_set(&input, &plan, &data, &cycles, ramps).unwrap();
    let unused = LensValues {
        height: &height,
        colour: ColourSource::Classes(&class, &UNUSED_CLASSES),
    };
    let reused = rebuild_lens_set(
        Reuse {
            prev: Some(&plain),
            dirty: &[],
            percentiles: Some(plain.percentiles()),
        },
        &input,
        &plan,
        &data,
        &unused,
        ramps,
    )
    .unwrap();
    let fresh = build_lens_set(&input, &plan, &data, &unused, ramps).unwrap();
    assert!(reused == fresh);
    assert!(reused != plain);
}

#[test]
fn length_mismatch_is_an_error() {
    let (city, files) = setup(1000, 8);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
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
    let data = SceneData::build(&input, common::LEAF_CELLS);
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
        let n: usize = set
            .chunks
            .iter()
            .map(|c| c.buildings.iter().map(Vec::len).sum::<usize>())
            .sum();
        assert_eq!(n, 1_000_000);
    }
    println!("lens set for 1,000,000 files: best of 5 = {best} ms");
}

#[test]
fn separate_equal_colour_array_matches_the_shared_path() {
    let (city, files) = setup(20_000, 11);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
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
    let d2 = SceneData::build(&i2, 64);
    let old = LensPlan::new(&i1, &SceneData::build(&i1, 64));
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

/// A lens set rebuilt for the chunks whose values changed equals one built
/// whole; a change that moves the 99th percentile rebuilds every chunk.
#[test]
fn a_chunk_rebuild_of_a_lens_set_equals_a_full_build() {
    let (city, files) = setup(120_000, 14);
    let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
    let data = SceneData::build(&input, 64);
    assert!(data.chunks.len() > 4);
    let plan = LensPlan::new(&input, &data);
    let vals = lines(files.len(), 7);
    let lens = |v: &[f32]| -> LensSet {
        build_lens_set(
            &input,
            &plan,
            &data,
            &LensValues {
                height: v,
                colour: ColourSource::Sequential(v),
            },
            ThemeRamps::NIGHT,
        )
        .unwrap()
    };
    let base = lens(&vals);
    let grid = data.grid();
    let key = |f: usize| grid.anchor_key(city.buildings[f].col, city.buildings[f].row);
    // One value up by a little: the percentile stays, one chunk changes.
    let mut v2 = vals.clone();
    v2[777] += 3.0;
    let new = rebuild_lens_set(
        Reuse {
            prev: Some(&base),
            dirty: &[key(777)],
            percentiles: None,
        },
        &input,
        &plan,
        &data,
        &LensValues {
            height: &v2,
            colour: ColourSource::Sequential(&v2),
        },
        ThemeRamps::NIGHT,
    )
    .unwrap();
    assert_eq!(new, lens(&v2));
    // Exactly, top sums included: what a further rebuild starts from.
    assert_eq!(format!("{new:?}"), format!("{:?}", lens(&v2)));
    let shared = new
        .chunks
        .iter()
        .zip(&base.chunks)
        .filter(|(a, b)| std::sync::Arc::ptr_eq(a, b))
        .count();
    assert_eq!(shared, data.chunks.len() - 1);
    // Every value doubled: the percentile moves, nothing is shared.
    let v3: Vec<f32> = vals.iter().map(|v| v * 2.0).collect();
    let new = rebuild_lens_set(
        Reuse {
            prev: Some(&base),
            dirty: &[],
            percentiles: None,
        },
        &input,
        &plan,
        &data,
        &LensValues {
            height: &v3,
            colour: ColourSource::Sequential(&v3),
        },
        ThemeRamps::NIGHT,
    )
    .unwrap();
    assert_eq!(new, lens(&v3));
    assert!(
        new.chunks
            .iter()
            .zip(&base.chunks)
            .all(|(a, b)| !std::sync::Arc::ptr_eq(a, b))
    );
}
