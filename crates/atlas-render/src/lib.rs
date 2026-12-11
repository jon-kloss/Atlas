//! The Atlas renderer core.
//!
//! - A [`MapCamera`] that keeps world positions in 64-bit floats and hands the
//!   GPU a camera-relative 32-bit view-projection matrix (SDD 18.5).
//! - [`BuildingInstance`], a 32-byte per-instance record carrying two sets of
//!   colour and height so a lens switch blends on the GPU.
//! - [`Renderer`], which opens a wgpu device on any window that provides raw
//!   window and display handles (or renders offscreen) and draws batches of
//!   instanced box buildings and rectangular blocks (merged blocks and
//!   plates, [`BlockInstance`]) over the ground plane.
//!
//! The library never names a windowing crate: the desktop shell passes a Tauri
//! window and the viewer example passes a winit window, both through
//! [`RenderWindow`].

mod camera;
mod instance;
mod renderer;
mod surface_state;

pub use camera::MapCamera;
pub use camera::camera_relative;
pub use instance::{BlockInstance, BlockRole, BuildingInstance, PLOT_INSET, pack_rgba};
pub use renderer::{
    AcquiredSurface, BufferId, BuildingBatch, FrameSkip, FrameStats, PhysicalSize, PresentFrame,
    PresentModePref, RenderError, RenderTarget, RenderWindow, Renderer, RendererOptions,
    SurfaceLink,
};
pub use surface_state::{SurfaceAction, SurfaceStatus, surface_action};

/// Night theme ground colour, `#070B18` (SDD 4.4), as sRGB bytes.
pub const NIGHT_GROUND_SRGB: [u8; 3] = [0x07, 0x0B, 0x18];

/// Re-exported so callers can name adapter details without depending on wgpu
/// directly.
pub use wgpu::{
    AdapterInfo, Backends, CompositeAlphaMode, PowerPreference, PresentMode, TextureFormat,
};
