//! Atlas scene: instance data at three levels of detail over the ground
//! tiles, and the per-frame choice of what to draw (SDD 18.1, 18.5, 19).
//!
//! - [`SceneData::build`] turns a city and its [`TileTree`] into one array
//!   per level of detail: buildings, merged module blocks and merged district
//!   blocks. Every tile owns one contiguous range of each, so drawing a tile
//!   at any level is one range, and neighbouring tiles merge into one draw.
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
//! No dependencies beyond `atlas-layout`: this crate compiles to WebAssembly.

pub mod camera_path;
mod data;
mod select;
mod view;

pub use atlas_layout::{Span, TileTree};
pub use camera_path::{CameraPose, DEFAULT_FRAMES, path_hash, pose, poses};
pub use data::{
    ANCHOR_CELLS, BlockRecord, BuildingRecord, DISTRICT_COLOURS, DISTRICT_PLATE_Z, MODULE_PLATE_Z,
    PLOT_INSET, Rep, SceneData, SceneNode, pack_rgba,
};
pub use select::{
    BatchKind, Caps, LodParams, RESERVED_DRAWS, SceneBatch, Selection, SelectionStats, select,
};
pub use view::{Aabb, View, Visibility};
