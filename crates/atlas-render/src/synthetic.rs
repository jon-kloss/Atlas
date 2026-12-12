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
    /// The worker's build: tile tree, scene data and the staged encodes, ms.
    pub build_ms: f64,
}

/// The source the worker builds from: the generated city and the synthetic
/// kind mix drawn from `seed`.
#[must_use]
pub fn synthetic_source(buildings: u32, seed: u64) -> (SceneSource, f64) {
    let clock = Stopwatch::start();
    let city = generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    });
    let files = synthetic_input(&city, seed);
    let unit_count = synthetic_unit_count(&city);
    let ms = clock.ms();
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
    let (source, generate_ms) = synthetic_source(buildings, seed);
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
    let build_ms = clock.ms();
    SyntheticScene {
        worker,
        source,
        batches,
        extent,
        generate_ms,
        build_ms,
    }
}
