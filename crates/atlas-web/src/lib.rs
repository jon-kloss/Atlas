//! Atlas in a web page (story #16): the synthetic city (#5), the tile tree
//! and scene (#7) and the renderer (#6) compiled to WebAssembly, flying the
//! scripted camera path of the frame benchmark (#8) on a canvas.
//!
//! The map in the webview is measured here as an alternative only; the
//! desktop app still draws natively under a transparent webview (SDD 18.8,
//! decision 0016).
//!
//! JavaScript API (WebAssembly only), see `ui/src/webmap/`:
//!
//! - `WebMap.start(canvas, buildings, seed, frames, quality)` generates the city and
//!   builds the scene inside WebAssembly, opens WebGPU (WebGL2 where WebGPU
//!   is missing) on the canvas and uploads the scene. `quality` is `high`,
//!   `hdr`, `msaa` or `low` (empty: the renderer's default, #228).
//! - `map.frame(index)` selects and draws path frame `index` and returns its
//!   counters and CPU times.
//! - `map.adapter_info()`, `map.facts()`, `map.take_gpu_times()`.
//!
//! The path, selection and batching are the same code as the native frame
//! benchmark: [`atlas_scene::pose`], [`atlas_scene::select`] with the default
//! caps, and the scene glue shared with `atlas-render`'s examples.

pub mod path;
pub mod quality;

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
pub use web::WebMap;
