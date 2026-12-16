//! Atlas scene: instance data at four levels of detail over the ground
//! tiles, the per-frame choice of what to draw (SDD 18.1, 18.5, 19), and the
//! zoom level in force (SDD 4.2).
//!
//! - [`SceneInput`] is what the scene is built from: the laid-out city and,
//!   per file, its [`Shape`], [`BuildingFlags`] and unit.
//! - [`SceneData::build`] turns a scene input into arrays per level of
//!   detail: buildings (one array per shape, SDD 18.5 "one instanced draw
//!   per shape"), merged module blocks, merged district blocks and, for a
//!   city with regions, merged region blocks. The arrays are split into
//!   chunks, one per anchor tile ([`SceneChunk`]), so an update rebuilds
//!   and uploads only the chunks it touches ([`SceneData::rebuild`]). Every
//!   tile owns one contiguous range of each array of its chunk, so drawing a
//!   tile at any level is one range per array, and neighbouring tiles of one
//!   anchor merge into one draw.
//! - [`select`] picks the tiles to draw and their level for a camera, never
//!   exceeding [`Caps`] (4,000 instances and 200 draw calls by default).
//!   Pure, deterministic and GPU-free.
//! - [`worker`] builds and updates the scene off the main thread and sends
//!   it as [`diff`] batches the frame loop applies without waiting
//!   (SDD 18.6); [`record`] is the renderer's instance byte layout.
//! - [`probe`] measures a view and [`next_level`] decides which of the five
//!   [`ZoomLevel`]s is in force, with 10% hysteresis; [`opening_level`] is
//!   where a small project starts. The zoom level is about the screen
//!   centre and drives labels and floors; the per-tile level of detail
//!   ([`Rep`]) is separate and keeps the caps.
//! - [`labels`] chooses and places the labels of a frame for the zoom
//!   level in force: at most 60, greedy by priority, within 0.5 ms, each
//!   kept at its slot from frame to frame (SDD 18.5, 19).
//! - [`camera_path`] is the scripted fly-over for frame-time capture: a
//!   pose is a pure function of the frame index.
//!
//! A merged block in tile T covers the buildings of one module (or district,
//! or region) whose plot origin lies in T, so every tile has complete forms of
//! exactly its own buildings and drawing a set of tiles never shows a
//! building twice or leaves a hole.
//!
//! No dependencies beyond `atlas-layout` and `atlas-core`: this crate
//! compiles to WebAssembly.

pub mod camera_path;
mod data;
pub mod diff;
mod fade;
pub mod floors;
#[cfg(not(target_arch = "wasm32"))]
pub mod from_graph;
mod highlight;
pub mod ids;
mod input;
pub mod labels;
pub mod lens;
mod paged;
pub mod pick;
pub mod record;
pub mod ribbons;
mod select;
mod view;
pub mod worker;
mod zoom;

pub use atlas_layout::{Span, TileTree};
pub use camera_path::{CameraPose, DEFAULT_FRAMES, path_hash, pose, poses};
pub use data::{
    ANCHOR_CELLS, BlockRecord, BuildingRecord, DISTRICT_COLOURS, DISTRICT_PLATE_Z, FLAT_HEIGHT,
    GHOST_BLOCK_RGB, GHOST_HEIGHT, Grid, LENS_MAX_HEIGHT, MODULE_PLATE_Z, Merge, NO_BLOCK,
    PLOT_INSET, REGION_PLATE_Z, Rep, RootMerges, SceneChunk, SceneData, SceneNode, Spot, TOP_CHUNK,
    TopBlocks, TopLinks, morton, pack_rgba,
};
pub use diff::{
    ApplyError, ArrayId, ArrayKind, DiffBatch, DiffReceiver, DiffSender, KIND_COUNT, SceneDiff,
    SceneModel, SceneSnapshot, SceneStage, Slot, diff_channel,
};
pub use fade::{Fade, Held};
pub use floors::{FloorError, FloorTable, SymbolIn, TableDiff};
pub use highlight::{CountedLabels, HighlightCounts, HighlightSet};
pub use ids::BuildingIds;
pub use input::{
    BuildingFlags, FileIn, SHAPE_COUNT, SYNTHETIC_MIX, SceneInput, Shape, synthetic_input,
    synthetic_unit_count,
};
pub use labels::{
    BUDGET_US as BUDGET_US_LABELS, Budget, DrawnFloors, FADE_MS as LABEL_FADE_MS, Floor, Focus,
    LABEL_PRIORITY, LabelFace, LabelFrame, LabelKey, LabelKind, LabelParams, LabelSource,
    LabelStats, LabelTarget, Labeler, PlacedLabel, Slot as LabelSlot, SyntheticLabels, TextMeasure,
    floors_from_strip,
};
pub use lens::{
    ChunkLens, ClassColour, ClassDef, ColourDef, ColourSource, CustomRow, CustomValues, DEFS,
    DIM_SATURATION, DIM_TOWARD_GROUND, HIGHLIGHT_TIERS, Hues, Legend, LegendClass, LegendScale,
    LensDef, LensError, LensId, LensPlan, LensSet, LensValues, MAX_CLASSES, Reuse, TIER_DIM,
    ThemeRamps, TopLens, build_lens_set, dim_colour, height_for, legend, p99, rebuild_lens_set,
    rebuild_lens_set_lit, rebuild_lens_set_tiered, tier_colour,
};
pub use paged::Paged;
pub use pick::{PickKind, PickNodes};
pub use select::{
    BatchFade, BatchKind, Caps, FADE_RESERVE, FADE_WAIT_MS, FadeReserve, LodParams, RESERVED_DRAWS,
    SceneBatch, Selection, SelectionStats, select, select_faded,
};
pub use view::{Aabb, View, ViewProjection, Visibility};
pub use worker::{
    BLEND_MS, LensColour, LensInput, PULSE_MS, SceneMsg, SceneSource, SceneWorker, WorkerConfig,
    encode_scene,
};
#[cfg(not(target_arch = "wasm32"))]
pub use worker::{SceneHandle, spawn};
pub use zoom::{
    CENTRE_BUILDING_PX, DISTRICT_SHARE, FACADE_SHARE, HYSTERESIS, LabelClass, LabelClassSet,
    LevelContent, MEDIAN_BUILDING_PX, MEDIAN_SAMPLES, ZoomLevel, ZoomProbe, ZoomState, next_level,
    opening_level, probe,
};
