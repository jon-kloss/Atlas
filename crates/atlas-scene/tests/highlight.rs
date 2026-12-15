//! The highlight set (#348): lit files keep their lens colour and height,
//! the rest dim toward the theme ground; the worker blends to it like a lens
//! switch, keeps it across lens switches and updates, and every stream
//! replays to exactly the direct build.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use atlas_core::NodeId;
use atlas_layout::{City, SyntheticParams, generate};
use atlas_scene::{
    ArrayId, ColourSource, DiffBatch, HIGHLIGHT_TIERS, HighlightCounts, HighlightSet, LensColour,
    LensId, LensInput, LensPlan, LensSet, LensValues, Reuse, SceneData, SceneDiff, SceneInput,
    SceneModel, SceneMsg, SceneSource, SceneStage, SceneWorker, Shape, Slot, TIER_DIM, ThemeRamps,
    WorkerConfig, build_lens_set, dim_colour, encode_scene, rebuild_lens_set_lit,
    rebuild_lens_set_tiered, synthetic_input, synthetic_unit_count, tier_colour,
};

const LEAF: u32 = 64;

fn source(buildings: u32, seed: u64) -> SceneSource {
    let mut city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    city.building_nodes = (0..city.buildings.len() as u64)
        .map(|i| NodeId(1_000 + 2 * i))
        .collect();
    SceneSource {
        unit_count: synthetic_unit_count(&city),
        files: files.into(),
        city: Arc::new(city),
    }
}

fn lines(n: usize, seed: u64) -> Arc<[f32]> {
    let mut rng = common::Rng(seed);
    (0..n).map(|_| rng.log_range(1.0, 5_000.0) as f32).collect()
}

fn size_lens(n: usize, seed: u64) -> LensInput {
    LensInput {
        id: LensId::Size,
        height: lines(n, seed),
        colour: LensColour::Height,
    }
}

fn structure_lens(src: &SceneSource, seed: u64) -> LensInput {
    LensInput {
        id: LensId::Structure,
        height: lines(src.files.len(), seed),
        colour: LensColour::Category(src.files.iter().map(|f| f.unit).collect()),
    }
}

fn worker() -> SceneWorker {
    SceneWorker::new(WorkerConfig {
        leaf_cells: LEAF,
        ramps: ThemeRamps::NIGHT,
    })
}

fn input(src: &SceneSource) -> SceneInput<'_> {
    SceneInput::new(&src.city, &src.files, src.unit_count)
}

/// The lens set of `lens` over `data`, lit by `lit` when given.
fn set_of(src: &SceneSource, data: &SceneData, lens: &LensInput, lit: Option<&[bool]>) -> LensSet {
    let input = input(src);
    let plan = LensPlan::new(&input, data);
    rebuild_lens_set_lit(
        Reuse::default(),
        &input,
        &plan,
        data,
        &lens.values(),
        lit,
        ThemeRamps::NIGHT,
    )
    .unwrap()
}

/// Every third file, by node id.
fn every_third(src: &SceneSource) -> HighlightSet {
    HighlightSet::nodes(src.city.building_nodes.iter().step_by(3).copied().collect())
}

fn apply_all(model: &mut SceneModel, batches: &[DiffBatch]) {
    for b in batches {
        model.apply(b).unwrap();
    }
}

fn assert_arrays(model: &SceneModel, want: &BTreeMap<ArrayId, Vec<u8>>) {
    for a in model.arrays.keys().chain(want.keys()) {
        let w = want.get(a).map_or(&[][..], Vec::as_slice);
        assert!(model.bytes(*a) == w, "{a:?} differs");
    }
}

fn build_msg(v: u64, src: &SceneSource, lens: Option<LensInput>) -> SceneMsg {
    SceneMsg::Build {
        input_version: v,
        source: src.clone(),
        lens,
        upto: SceneStage::Measured,
    }
}

/// Each building's file index and lens values, chunk by chunk.
fn by_file(data: &SceneData, set: &LensSet) -> Vec<(u32, (f32, u32))> {
    let mut out = Vec::new();
    for (c, l) in data.chunks.iter().zip(&set.chunks) {
        for s in 0..atlas_scene::SHAPE_COUNT {
            for (r, v) in c.buildings[s].iter().zip(&l.buildings[s]) {
                out.push((data.ids.file(r.id).unwrap(), *v));
            }
        }
    }
    out
}

fn rgb(c: u32) -> [u8; 3] {
    let b = c.to_le_bytes();
    [b[0], b[1], b[2]]
}

#[test]
fn lit_files_keep_their_colour_and_the_rest_dim() {
    let src = source(20_000, 3);
    let data = SceneData::build(&input(&src), LEAF);
    for lens in [structure_lens(&src, 1), size_lens(src.files.len(), 2)] {
        let plain = set_of(&src, &data, &lens, None);
        let mask = every_third(&src).mask(&src.city);
        assert_eq!(
            mask.iter().filter(|&&m| m).count(),
            src.files.len().div_ceil(3)
        );
        let lit = set_of(&src, &data, &lens, Some(&mask));
        // Everything lit is the plain lens, to the byte.
        assert_eq!(
            set_of(&src, &data, &lens, Some(&vec![true; mask.len()])),
            plain
        );
        let (p, l) = (by_file(&data, &plain), by_file(&data, &lit));
        assert_eq!(p.len(), src.files.len());
        for ((f, (ph, pc)), (g, (lh, lc))) in p.iter().zip(&l) {
            assert_eq!(f, g);
            assert_eq!(ph.to_bits(), lh.to_bits(), "heights never change");
            if mask[*f as usize] {
                assert_eq!(pc, lc);
            } else {
                assert_eq!(rgb(*lc), dim_colour(rgb(*pc), ThemeRamps::NIGHT.ground));
            }
        }
        // Merged blocks average their buildings, so a block's colour is
        // darker than the plain one where any file in it is dimmed.
        let lum = |c: u32| rgb(c).iter().map(|&x| u32::from(x)).sum::<u32>();
        let darker = lit
            .chunks
            .iter()
            .zip(&plain.chunks)
            .flat_map(|(a, b)| a.module_blocks.iter().zip(&b.module_blocks))
            .filter(|(a, b)| lum(a.1) < lum(b.1))
            .count();
        assert!(darker > 0);
    }
}

/// Files lit by layer (#449): file i of every third is in the set at tier
/// `(i / 3) % 5`, so every tier and one past the last appear.
fn layered(src: &SceneSource) -> HighlightSet {
    HighlightSet::tiered(
        src.city
            .building_nodes
            .iter()
            .enumerate()
            .step_by(3)
            .map(|(i, &id)| (id, ((i / 3) % 5) as u8))
            .collect(),
    )
}

#[test]
fn tiers_dim_lit_files_by_layer_and_leave_heights_alone() {
    let src = source(20_000, 5);
    let data = SceneData::build(&input(&src), LEAF);
    let set = layered(&src);
    let mask = set.mask(&src.city);
    let tiers = set.tiers(&src.city).unwrap();
    assert_eq!(mask, every_third(&src).mask(&src.city));
    for lens in [structure_lens(&src, 1), size_lens(src.files.len(), 2)] {
        let inp = input(&src);
        let plan = LensPlan::new(&inp, &data);
        let tiered = |tiers: Option<&[u8]>| {
            rebuild_lens_set_tiered(
                Reuse::default(),
                &inp,
                &plan,
                &data,
                &lens.values(),
                Some(&mask),
                tiers,
                ThemeRamps::NIGHT,
            )
            .unwrap()
        };
        let plain = set_of(&src, &data, &lens, None);
        let lit = set_of(&src, &data, &lens, Some(&mask));
        // No tiers, or every tier 0, is the plain highlight to the byte.
        assert_eq!(tiered(None), lit);
        assert_eq!(tiered(Some(&vec![0; tiers.len()])), lit);
        let t = tiered(Some(&tiers));
        let (p, l) = (by_file(&data, &plain), by_file(&data, &t));
        let mut seen = [0usize; HIGHLIGHT_TIERS];
        for ((f, (ph, pc)), (g, (th, tc))) in p.iter().zip(&l) {
            assert_eq!(f, g);
            assert_eq!(ph.to_bits(), th.to_bits(), "heights never change");
            let f = *f as usize;
            let ground = ThemeRamps::NIGHT.ground;
            if mask[f] {
                let tier = usize::from(tiers[f]).min(HIGHLIGHT_TIERS - 1);
                seen[tier] += 1;
                assert_eq!(rgb(*tc), tier_colour(rgb(*pc), ground, tier));
            } else {
                assert_eq!(rgb(*tc), dim_colour(rgb(*pc), ground));
            }
        }
        assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
        // A tier list of the wrong length is refused.
        assert!(
            rebuild_lens_set_tiered(
                Reuse::default(),
                &inp,
                &plan,
                &data,
                &lens.values(),
                Some(&mask),
                Some(&[0, 1]),
                ThemeRamps::NIGHT,
            )
            .is_err()
        );
    }
}

#[test]
fn deeper_tiers_are_dimmer_and_every_tier_is_brighter_than_outside() {
    let orange = [0xE6, 0x9F, 0x00];
    let night = ThemeRamps::NIGHT.ground;
    let paper = ThemeRamps::BLUEPRINT.ground;
    assert_eq!(tier_colour(orange, night, 0), orange);
    // How far a colour is from a theme's ground: dimming closes it.
    let gap = |c: [u8; 3], g: [u8; 3]| {
        c.iter()
            .zip(&g)
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
    };
    // Each tier is closer to the ground than the one before, and farther
    // than a file outside the set, on both themes.
    for g in [night, paper] {
        let mut last = gap(orange, g);
        for t in 1..HIGHLIGHT_TIERS {
            let c = gap(tier_colour(orange, g, t), g);
            assert!(
                c < last && c > gap(dim_colour(orange, g), g),
                "tier {t}: {c}"
            );
            last = c;
        }
    }
    // Past the last tier is the last tier.
    assert_eq!(
        tier_colour(orange, night, HIGHLIGHT_TIERS + 3),
        tier_colour(orange, night, HIGHLIGHT_TIERS - 1)
    );
    assert!(TIER_DIM.windows(2).all(|w| w[0] < w[1]) && TIER_DIM[HIGHLIGHT_TIERS - 1] < 1.0);
}

#[test]
fn the_worker_draws_a_tiered_set_like_the_direct_build() {
    let src = source(10_000, 6);
    let data = SceneData::build(&input(&src), LEAF);
    let lens = size_lens(src.files.len(), 4);
    let set = layered(&src);
    let mask = set.mask(&src.city);
    let tiers = set.tiers(&src.city).unwrap();
    let plain = set_of(&src, &data, &lens, None);
    let inp = input(&src);
    let want = rebuild_lens_set_tiered(
        Reuse::default(),
        &inp,
        &LensPlan::new(&inp, &data),
        &data,
        &lens.values(),
        Some(&mask),
        Some(&tiers),
        ThemeRamps::NIGHT,
    )
    .unwrap();
    assert_ne!(want, set_of(&src, &data, &lens, Some(&mask)));

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens)), 0));
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Highlight(Some(set.clone())), 1_000),
    );
    assert_eq!(m.shown, Some(Slot::B));
    assert_arrays(&m, &encode_scene(&data, [Some(&plain), Some(&want)]));
    assert_eq!(w.lit().map(|l| l.to_vec()), Some(mask));
    // The same members at other tiers are a new set.
    let flat = HighlightSet::nodes(match &set {
        HighlightSet::Tiered(ids) => ids.iter().map(|&(id, _)| id).collect(),
        _ => unreachable!(),
    });
    assert!(
        !w.handle(
            SceneMsg::Highlight(Some(flat)),
            1_000 + atlas_scene::BLEND_MS
        )
        .is_empty()
    );
}

#[test]
fn dimming_moves_toward_the_ground_of_each_theme() {
    let orange = [0xE6, 0x9F, 0x00];
    let night = dim_colour(orange, ThemeRamps::NIGHT.ground);
    let paper = dim_colour(orange, ThemeRamps::BLUEPRINT.ground);
    let sum = |c: [u8; 3]| c.iter().map(|&x| u32::from(x)).sum::<u32>();
    // Night: no channel above half the brightest of the colour.
    assert!(night.iter().all(|&c| c < 0xE6 / 2), "{night:?}");
    assert!(sum(paper) > sum(orange), "{paper:?}");
    // Less saturated: the channels are closer together.
    let spread = |c: [u8; 3]| c.iter().max().unwrap() - c.iter().min().unwrap();
    assert!(spread(night) < spread(orange) / 3);
    assert!(spread(paper) < spread(orange) / 3);
    // A grey on a ground of the same grey stays put.
    assert_eq!(dim_colour([40, 40, 40], [40, 40, 40]), [40, 40, 40]);
}

#[test]
fn a_mask_of_the_wrong_length_is_refused() {
    let src = source(2_000, 4);
    let data = SceneData::build(&input(&src), LEAF);
    let lens = size_lens(src.files.len(), 1);
    let input = input(&src);
    let plan = LensPlan::new(&input, &data);
    assert!(
        rebuild_lens_set_lit(
            Reuse::default(),
            &input,
            &plan,
            &data,
            &lens.values(),
            Some(&[true; 3]),
            ThemeRamps::NIGHT,
        )
        .is_err()
    );
}

#[test]
fn the_worker_blends_to_the_highlight_and_back() {
    let src = source(10_000, 5);
    let data = SceneData::build(&input(&src), LEAF);
    let lens = structure_lens(&src, 1);
    let set = every_third(&src);
    let mask = set.mask(&src.city);
    let plain = set_of(&src, &data, &lens, None);
    let lit = set_of(&src, &data, &lens, Some(&mask));

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens.clone())), 0));
    let b = w.handle(SceneMsg::Highlight(Some(set.clone())), 1_000);
    assert_eq!(b.len(), 1);
    assert!(b[0].diffs.iter().all(|d| matches!(
        d,
        SceneDiff::LensSet { slot: Slot::B, .. } | SceneDiff::Show { slot: Slot::B }
    )));
    apply_all(&mut m, &b);
    assert_eq!(m.shown, Some(Slot::B));
    assert_arrays(&m, &encode_scene(&data, [Some(&plain), Some(&lit)]));
    assert_eq!(w.highlight(), Some(&set));
    // The same set again does nothing.
    assert!(w.handle(SceneMsg::Highlight(Some(set)), 2_000).is_empty());
    // Cleared mid-blend: waits, then blends back to the plain lens.
    assert!(w.handle(SceneMsg::Highlight(None), 1_100).is_empty());
    assert!(w.next_deadline().is_some());
    let b = w.handle(SceneMsg::Tick, 1_000 + atlas_scene::BLEND_MS);
    apply_all(&mut m, &b);
    assert_eq!(m.shown, Some(Slot::A));
    assert_arrays(&m, &encode_scene(&data, [Some(&plain), Some(&lit)]));
    assert_eq!(w.highlight(), None);
}

#[test]
fn the_highlight_follows_a_lens_switch() {
    let src = source(10_000, 6);
    let data = SceneData::build(&input(&src), LEAF);
    let structure = structure_lens(&src, 1);
    let size = size_lens(src.files.len(), 2);
    let set = every_third(&src);
    let mask = set.mask(&src.city);

    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(
        &mut m,
        &w.handle(build_msg(1, &src, Some(structure.clone())), 0),
    );
    apply_all(&mut m, &w.handle(SceneMsg::Highlight(Some(set)), 1_000));
    apply_all(&mut m, &w.handle(SceneMsg::Lens(size.clone()), 2_000));
    assert_arrays(
        &m,
        &encode_scene(
            &data,
            [
                Some(&set_of(&src, &data, &size, Some(&mask))),
                Some(&set_of(&src, &data, &structure, Some(&mask))),
            ],
        ),
    );
}

#[test]
fn a_highlight_before_the_measure_is_applied_by_it() {
    let src = source(5_000, 7);
    let data = SceneData::build(&input(&src), LEAF);
    let lens = size_lens(src.files.len(), 3);
    let set = every_third(&src);
    let lit = set_of(&src, &data, &lens, Some(&set.mask(&src.city)));

    let mut w = worker();
    let mut m = SceneModel::default();
    assert!(w.handle(SceneMsg::Highlight(Some(set)), 0).is_empty());
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens)), 0));
    assert_arrays(&m, &encode_scene(&data, [Some(&lit), Some(&lit)]));
}

/// `src` with an edit to its city and files.
fn edited(
    src: &SceneSource,
    edit: impl FnOnce(&mut City, &mut Vec<atlas_scene::FileIn>),
) -> SceneSource {
    let mut city: City = (*src.city).clone();
    let mut files = src.files.to_vec();
    edit(&mut city, &mut files);
    SceneSource {
        unit_count: src.unit_count,
        city: Arc::new(city),
        files: files.into(),
    }
}

/// `lens` with entry `f` removed (`None`) or a value inserted at `f`.
fn with_value(lens: &LensInput, f: usize, v: Option<f32>) -> LensInput {
    let mut h = lens.height.to_vec();
    match v {
        None => {
            h.remove(f);
        }
        Some(v) => h.insert(f, v),
    }
    LensInput {
        id: lens.id,
        height: h.into(),
        colour: LensColour::Height,
    }
}

#[test]
fn updates_keep_the_highlight_and_rebuild_only_what_changed() {
    let src = source(120_000, 16);
    let lens = size_lens(src.files.len(), 8);
    // Lit by node id: the set survives indices shifting.
    let set = every_third(&src);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens.clone())), 0));
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Highlight(Some(set.clone())), 1_000),
    );
    assert!(w.data().unwrap().chunks.len() > 4);

    // Remove a lit file far from the end, then add a file (not in the set)
    // right after another.
    let removed = edited(&src, |c, f| {
        c.buildings.remove(30_000);
        c.building_nodes.remove(30_000);
        f.remove(30_000);
    });
    let removed_lens = with_value(&lens, 30_000, None);
    let added = edited(&removed, |c, f| {
        let node = NodeId(c.building_nodes[70_000].0 + 1);
        c.buildings.insert(70_001, c.buildings[70_000]);
        c.building_nodes.insert(70_001, node);
        f.insert(70_001, f[70_000]);
    });
    let added_lens = with_value(&removed_lens, 70_001, Some(42.0));
    for (v, (next, next_lens)) in [(removed, removed_lens), (added, added_lens)]
        .into_iter()
        .enumerate()
    {
        let b = w.handle(
            SceneMsg::Update {
                input_version: v as u64 + 2,
                source: next.clone(),
                changed: Vec::new(),
                report: None,
                lens: Some(next_lens.clone()),
            },
            10_000 * (v as u64 + 1),
        );
        apply_all(&mut m, &b);
        let st = w.last_update();
        assert!(!st.full && st.rebuilt <= 1, "{st:?}");
        // The first update after the blend writes the lit values into
        // the plain slot too, as after any lens switch; later ones encode
        // only the changed chunk.
        if v > 0 {
            assert_eq!(st.encoded, 1, "{st:?}");
        }
        let snap = m.snapshot.as_ref().unwrap().data.clone();
        let data = SceneData::build_with_ids(&input(&next), Arc::clone(&snap.ids), LEAF);
        let mask = set.mask(&next.city);
        assert_eq!(w.lit().map(|l| l.to_vec()), Some(mask.clone()));
        let lit = set_of(&next, &data, &next_lens, Some(&mask));
        assert_arrays(&m, &encode_scene(&data, [Some(&lit), Some(&lit)]));
    }
}

#[test]
fn a_new_set_over_an_update_replays_exactly() {
    let src = source(20_000, 9);
    let lens = structure_lens(&src, 2);
    let mut w = worker();
    let mut m = SceneModel::default();
    apply_all(&mut m, &w.handle(build_msg(1, &src, Some(lens.clone())), 0));
    let first = HighlightSet::files((0..20_000).step_by(7).collect());
    let second = HighlightSet::files((0..20_000).step_by(5).collect());
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Highlight(Some(first.clone())), 1_000),
    );
    apply_all(
        &mut m,
        &w.handle(SceneMsg::Highlight(Some(second.clone())), 2_000),
    );
    let data = SceneData::build(&input(&src), LEAF);
    assert_arrays(
        &m,
        &encode_scene(
            &data,
            [
                Some(&set_of(&src, &data, &lens, Some(&second.mask(&src.city)))),
                Some(&set_of(&src, &data, &lens, Some(&first.mask(&src.city)))),
            ],
        ),
    );
}

#[test]
fn counts_match_the_mask() {
    let src = source(20_000, 10);
    let mask = every_third(&src).mask(&src.city);
    let c = HighlightCounts::new(&src.city, &mask);
    assert_eq!(c.lit as usize, mask.iter().filter(|&&m| m).count());
    assert_eq!(c.districts.iter().sum::<u32>(), c.lit);
    assert_eq!(c.districts.len(), src.city.districts.len());
    assert!(c.lit_districts() > 0);
    // Ghosts count: they are files on the map.
    assert!(src.files.iter().any(|f| f.shape == Shape::Ghost) || c.lit > 0);
}

/// Time to build a lit lens set at 1,000,000 files, against the plain one
/// (`cargo test --release -p atlas-scene --test highlight -- --ignored --nocapture`).
#[test]
#[ignore = "timing: run in release"]
fn million_file_highlight_time() {
    let src = source(1_000_000, SyntheticParams::default().seed);
    let input = input(&src);
    let data = SceneData::build(&input, LEAF);
    let plan = LensPlan::new(&input, &data);
    let vals = lines(src.files.len(), 4);
    let values = LensValues {
        height: &vals,
        colour: ColourSource::Sequential(&vals),
    };
    let set = HighlightSet::nodes(
        src.city
            .building_nodes
            .iter()
            .step_by(26)
            .copied()
            .collect(),
    );
    let best = |f: &dyn Fn()| {
        (0..5)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mask_ms = best(&|| {
        std::hint::black_box(set.mask(&src.city));
    });
    let mask = set.mask(&src.city);
    let plain_ms = best(&|| {
        std::hint::black_box(
            build_lens_set(&input, &plan, &data, &values, ThemeRamps::NIGHT).unwrap(),
        );
    });
    let lit_ms = best(&|| {
        std::hint::black_box(
            rebuild_lens_set_lit(
                Reuse::default(),
                &input,
                &plan,
                &data,
                &values,
                Some(&mask),
                ThemeRamps::NIGHT,
            )
            .unwrap(),
        );
    });
    // The same files by layer (#449): tiers 0 to 3 and their lens set.
    let tiered = HighlightSet::tiered(
        src.city
            .building_nodes
            .iter()
            .step_by(26)
            .enumerate()
            .map(|(i, &id)| (id, (i % 4) as u8))
            .collect(),
    );
    let tiers_ms = best(&|| {
        std::hint::black_box(tiered.tiers(&src.city));
    });
    let tiers = tiered.tiers(&src.city).unwrap();
    let tiered_ms = best(&|| {
        std::hint::black_box(
            rebuild_lens_set_tiered(
                Reuse::default(),
                &input,
                &plan,
                &data,
                &values,
                Some(&mask),
                Some(&tiers),
                ThemeRamps::NIGHT,
            )
            .unwrap(),
        );
    });
    let counts_ms = best(&|| {
        std::hint::black_box(HighlightCounts::new(&src.city, &mask));
    });
    // The whole worker message: mask, set and encoded diffs.
    let mut w = worker();
    w.handle(build_msg(1, &src, Some(size_lens(src.files.len(), 4))), 0);
    let t = Instant::now();
    let b = w.handle(SceneMsg::Highlight(Some(set)), 10_000);
    let msg_ms = t.elapsed().as_secs_f64() * 1e3;
    let bytes: usize = b
        .iter()
        .flat_map(|b| &b.diffs)
        .map(|d| match d {
            SceneDiff::LensSet { bytes, .. } => bytes.len(),
            _ => 0,
        })
        .sum();
    println!(
        "highlight at 1,000,000 files ({} lit): mask {mask_ms:.1} ms, plain lens set {plain_ms:.1} ms, \
         lit lens set {lit_ms:.1} ms, tiers {tiers_ms:.1} ms, tiered lens set {tiered_ms:.1} ms, \
         counts {counts_ms:.1} ms, worker message {msg_ms:.1} ms ({:.1} MB of lens diffs)",
        mask.iter().filter(|&&m| m).count(),
        bytes as f64 / 1e6
    );
}
