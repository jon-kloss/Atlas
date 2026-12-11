//! Atlas layout: the ground grid, size buckets and first-survey packing from
//! SDD 4.3, the ground tile quadtree (SDD 18.5), plus a seeded synthetic city generator for the renderer gate.
//!
//! No dependencies, so this crate compiles to WebAssembly unchanged.

pub mod grid;
pub mod pack;
pub mod synthetic;
pub mod tiles;

pub use grid::{Bucket, Cell, Plot, Rect};
pub use synthetic::{Building, Container, SyntheticCity, SyntheticParams, generate};
pub use tiles::{NO_NODE, Span, TileNode, TileTree};
