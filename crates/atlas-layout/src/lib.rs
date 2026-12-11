//! Atlas layout: the ground grid, size buckets and first-survey packing from
//! SDD 4.3, plus a seeded synthetic city generator for the renderer gate.
//!
//! No dependencies, so this crate compiles to WebAssembly unchanged.

pub mod grid;
pub mod pack;
pub mod synthetic;

pub use grid::{Bucket, Cell, Plot, Rect};
pub use synthetic::{Building, Container, SyntheticCity, SyntheticParams, generate};
