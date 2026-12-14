//! The seeded synthetic city as scene-worker batches: what the viewer, the
//! frame benchmark, the desktop shell and the web build draw until a real
//! repository is wired in (SDD 18.6). Pure and WebAssembly-safe: the worker
//! runs synchronously here, `SceneWorker::handle` with no thread.

use std::sync::Arc;

use atlas_layout::{SyntheticParams, generate};
use atlas_scene::{
    DiffBatch, SceneMsg, SceneSource, SceneStage, SceneWorker, WorkerConfig, synthetic_input,
    synthetic_unit_count,
};

use crate::renderer::Stopwatch;

/// Leaf tile side used for the synthetic city, in cells (the worker's
/// default).
pub const LEAF_CELLS: u32 = 64;

/// A built synthetic city: the worker that built it (for later lens
/// switches), its batches in order, and how long each step took.
pub struct SyntheticScene {
    pub worker: SceneWorker,
    pub source: SceneSource,
    /// Every batch of the build, ground to measured.
    pub batches: Vec<DiffBatch>,
    /// City extent in cells (columns, rows).
    pub extent: (u32, u32),
    /// Generating the city, ms.
    pub generate_ms: f64,
    /// The synthetic kind mix and the worker's build (tile tree, scene data
    /// and the staged encodes), ms.
    pub build_ms: f64,
}

/// The source the worker builds from: the generated city and the synthetic
/// kind mix drawn from `seed`. The time returned is generating the city
/// only, as the M0 reports' `city_generate_s`.
#[must_use]
pub fn synthetic_source(buildings: u32, seed: u64) -> (SceneSource, f64) {
    let clock = Stopwatch::start();
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let ms = clock.ms();
    let files = synthetic_input(&city, seed);
    let unit_count = synthetic_unit_count(&city);
    (
        SceneSource {
            city: Arc::new(city),
            files: files.into(),
            unit_count,
        },
        ms,
    )
}

/// Generates `buildings` buildings from `seed` and builds the scene with a
/// [`SceneWorker`] up to the measured stage with the city's own heights and
/// colours. Deterministic for a seed.
#[must_use]
pub fn synthetic_scene(buildings: u32, seed: u64) -> SyntheticScene {
    let clock = Stopwatch::start();
    let (source, generate_ms) = synthetic_source(buildings, seed);
    // The kind mix counted with the scene build, as before #106.
    let input_ms = clock.ms() - generate_ms;
    let extent = source.city.extent;
    let mut worker = SceneWorker::new(WorkerConfig {
        leaf_cells: LEAF_CELLS,
        ..WorkerConfig::default()
    });
    let clock = Stopwatch::start();
    let batches = worker.handle(
        SceneMsg::Build {
            input_version: 1,
            source: source.clone(),
            lens: None,
            upto: SceneStage::Measured,
        },
        0,
    );
    let build_ms = clock.ms() + input_ms;
    SyntheticScene {
        worker,
        source,
        batches,
        extent,
        generate_ms,
        build_ms,
    }
}

/// Seeded stand-in symbols for every source-like building of `scene`
/// (towers, test towers, halls, drums), stored in a floor table and sent
/// through the worker, so the viewer shows facade floors (#107) before real
/// symbols are wired in. Every seventh file with floors has one lit band.
/// Returns the worker's batches to apply after the build's. Deterministic
/// for a seed. Files past what the table can hold keep a plain facade.
#[must_use]
pub fn synthetic_floors(scene: &mut SyntheticScene, seed: u64) -> Vec<DiffBatch> {
    use atlas_scene::{FloorTable, Shape, SymbolIn};
    let mut table = FloorTable::new();
    let mut strips = Vec::new();
    let mut symbols = Vec::new();
    for (i, f) in scene.source.files.iter().enumerate() {
        if !matches!(
            f.shape,
            Shape::Tower | Shape::TestTower | Shape::Hall | Shape::Drum
        ) {
            continue;
        }
        let mut rng = Mix(seed ^ (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        if rng.below(6) == 0 {
            continue; // no symbols: a plain facade
        }
        symbols.clear();
        let mut line = 1 + rng.below(12) as u32;
        for _ in 0..2 + rng.below(14) {
            let start = line;
            if rng.below(4) == 0 {
                // A class with a few methods.
                let class = symbols.len() as u32;
                let mut end = start;
                let mut members = Vec::new();
                for _ in 0..1 + rng.below(5) {
                    let s = end + 1 + rng.below(2) as u32;
                    end = s + 2 + rng.below(30) as u32;
                    members.push((s, end));
                }
                end += 1;
                symbols.push(SymbolIn {
                    node: f.node,
                    start_line: start,
                    end_line: end,
                    parent_class: None,
                });
                for (s, e) in members {
                    symbols.push(SymbolIn {
                        node: f.node,
                        start_line: s,
                        end_line: e,
                        parent_class: Some(class),
                    });
                }
                line = end + 1;
            } else {
                let end = start + 2 + rng.below(60) as u32;
                symbols.push(SymbolIn {
                    node: f.node,
                    start_line: start,
                    end_line: end,
                    parent_class: None,
                });
                line = end + 1;
            }
            line += rng.below(8) as u32;
        }
        let Ok(strip) = table.insert(i as u32, &symbols, line) else {
            break; // table full
        };
        if strip != 0 {
            if strips.len() % 7 == 3 {
                let lit = rng.below(u64::from(strip & 0xFF)) as u32;
                let _ = table.set_lit(i as u32, &[lit]);
            }
            strips.push((i as u32, strip));
        }
    }
    scene.worker.handle(
        SceneMsg::Floors {
            offset: 0,
            words: table.words().into(),
            strips,
        },
        0,
    )
}

/// The seeded ribbon workload (#437): edges between the buildings of
/// `city`, every kind and confidence, through a ribbon table and one view
/// at `grain` with Possible edges counted, so solid, thinner, dashed and
/// dotted highways all appear. Most edges join nearby files and the rest
/// go anywhere, so highways have the spread of counts real ones have. For
/// the frame benchmark and the viewer until real links reach the map
/// (story 09); with enough districts the view holds exactly 150, the cap.
/// Deterministic for a city and seed.
#[must_use]
pub fn synthetic_ribbons(
    city: &atlas_layout::City,
    seed: u64,
    grain: atlas_scene::ribbons::Grain,
) -> atlas_scene::ribbons::RibbonSet {
    synthetic_ribbon_table(city, seed).view(
        city,
        &atlas_scene::ribbons::ViewParams {
            grain,
            include_possible: true,
            ..atlas_scene::ribbons::ViewParams::default()
        },
    )
}

/// The ribbon table [`synthetic_ribbons`] views: about three seeded edges
/// per building (at most 3,000,000). Deterministic for a city and seed.
#[must_use]
pub fn synthetic_ribbon_table(
    city: &atlas_layout::City,
    seed: u64,
) -> atlas_scene::ribbons::RibbonTable {
    use atlas_core::{Confidence, EdgeKind};
    use atlas_scene::ribbons::{RibbonEdge, RibbonTable};
    let len = city.buildings.len() as u64;
    if len < 2 {
        return RibbonTable::build(city, [], &[]);
    }
    let mut rng = Mix(seed ^ 0x0123_4567_89AB_CDEF);
    // Kinds weighted towards dependency edges, as real repositories are;
    // one past the end is changes-with.
    const KINDS: [u8; 20] = [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 4, 5, 6, 8, 9, 10, 11];
    // A highway takes the kind and confidence most of its edges have, so
    // both are drawn per pair of districts, with a little noise, and every
    // kind and class shows up among the highways.
    let district = |b: u64| {
        let m = city.buildings[b as usize].module;
        city.modules
            .get(m as usize)
            .map_or(u64::from(m), |m| u64::from(m.parent))
    };
    let mut edges = Vec::with_capacity((len * 3).min(3_000_000) as usize);
    for _ in 0..(len * 3).min(3_000_000) {
        let src = rng.below(len);
        let dst = if rng.below(3) == 0 {
            rng.below(len)
        } else {
            (src + 1 + rng.below(len.min(2_000))) % len
        };
        // Edges inside one district take their kind per module pair, so
        // module highways there differ too.
        let (a, b) = if district(src) == district(dst) {
            // Bit 31 marks a module id; it survives the shift below.
            let m = |x: u64| u64::from(city.buildings[x as usize].module) | 1 << 31;
            (m(src), m(dst))
        } else {
            (district(src), district(dst))
        };
        let pair = a.min(b) << 32 ^ a.max(b);
        let mut pick = Mix(pair ^ seed);
        let (mut kind, mut conf) = (pick.below(KINDS.len() as u64 + 1), pick.below(10));
        if rng.below(5) == 0 {
            (kind, conf) = (rng.below(KINDS.len() as u64 + 1), rng.below(10));
        }
        let kind = KINDS
            .get(kind as usize)
            .and_then(|&k| EdgeKind::from_value(k))
            .unwrap_or(EdgeKind::ChangesWith);
        let confidence = Confidence::from_value(match conf {
            0 | 1 => 0,
            2 | 3 => 1,
            4..=8 => 2,
            _ => 3,
        })
        .unwrap_or(Confidence::Resolved);
        edges.push(RibbonEdge {
            src: src as u32,
            dst: dst as u32,
            kind,
            confidence,
            count: 1 + rng.below(4) as u32,
        });
    }
    RibbonTable::build(city, edges, &[])
}

/// splitmix64: a small seeded generator for the stand-in symbols.
struct Mix(u64);

impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}
