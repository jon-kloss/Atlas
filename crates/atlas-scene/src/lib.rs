//! Atlas scene: instance data at three levels of detail over the ground
//! tiles, and the per-frame choice of what to draw (SDD 18.1, 18.5, 19).
//!
//! - [`SceneInput`] is what the scene is built from: the laid-out city and,
//!   per file, its [`Shape`], [`BuildingFlags`] and unit.
//! - [`SceneData::build`] turns a scene input and its [`TileTree`] into
//!   arrays per level of detail: buildings (one array per shape, SDD 18.5
//!   "one instanced draw per shape"), merged module blocks and merged
//!   district blocks. Every tile owns one contiguous range of each, so
//!   drawing a tile at any level is one range per array, and neighbouring
//!   tiles merge into one draw.
//! - [`select`] picks the tiles to draw and their level for a camera, never
//!   exceeding [`Caps`] (4,000 instances and 200 draw calls by default).
//!   Pure, deterministic and GPU-free.
//! - [`camera_path`] is the scripted fly-over for frame-time capture: a
//!   pose is a pure function of the frame index.
//!
//! A merged block in tile T covers the buildings of one module (or district)
//! whose plot origin lies in T, so every tile has three complete forms of
//! exactly its own buildings and drawing a set of tiles never shows a
//! building twice or leaves a hole.
//!
//! No dependencies beyond `atlas-layout` and `atlas-core`: this crate
//! compiles to WebAssembly.

pub mod camera_path;
mod data;
mod input;
pub mod lens;
mod select;
mod view;

pub use atlas_layout::{Span, TileTree};
pub use camera_path::{CameraPose, DEFAULT_FRAMES, path_hash, pose, poses};
pub use data::{
    ANCHOR_CELLS, BlockRecord, BuildingRecord, DISTRICT_COLOURS, DISTRICT_PLATE_Z, FLAT_HEIGHT,
    GHOST_BLOCK_RGB, GHOST_HEIGHT, MODULE_PLATE_Z, PLOT_INSET, Rep, SceneData, SceneNode,
    pack_rgba,
};
pub use input::{
    BuildingFlags, FileIn, SHAPE_COUNT, SYNTHETIC_MIX, SceneInput, Shape, synthetic_input,
    synthetic_unit_count,
};
pub use lens::{
    ColourSource, Legend, LegendScale, LensError, LensId, LensPlan, LensSet, LensValues,
    ThemeRamps, build_lens_set, height_for, legend, p99,
};
pub use select::{
    BatchKind, Caps, LodParams, RESERVED_DRAWS, SceneBatch, Selection, SelectionStats, select,
};
pub use view::{Aabb, View, Visibility};
