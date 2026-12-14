//! The Atlas renderer core.
//!
//! - A [`MapCamera`] that keeps world positions in 64-bit floats and hands the
//!   GPU a camera-relative 32-bit view-projection matrix (SDD 18.5).
//! - [`BuildingInstance`], a 40-byte per-instance record carrying two sets of
//!   colour and height so a lens switch blends on the GPU, plus the shape and
//!   badge flags, the floor strip and the pick id.
//! - [`Renderer`], which opens a wgpu device on any window that provides raw
//!   window and display handles (or renders offscreen) and draws batches of
//!   instanced buildings in the seven shapes of SDD 4.1 (one draw per batch,
//!   with that batch's shape mesh) and rectangular blocks (merged blocks and
//!   plates, [`BlockInstance`]) over the ground plane.
//!
//! - [`MapRenderer`], scene in and frame out: the GPU buffer of every scene
//!   array, scene diffs applied between frames, selection within the caps
//!   and the draw (#106). [`synthetic`] builds the seeded synthetic city as
//!   scene-worker batches for it.
//!
//! - Night's bloom and the [`Governor`] that steps bloom and anti-aliasing
//!   down the [`QualityLevel`] ladder when frames are slow (#114, SDD 19).
//! - Picking (#109): [`MapRenderer::pick`] reads what lies under a pixel
//!   from a 1 x 1 id buffer without waiting for the GPU
//!   ([`MapRenderer::picked`] gives [`PickResult`]s), and
//!   [`MapRenderer::set_hover`] and [`MapRenderer::set_selection`] draw the
//!   hovered and selected item in the theme's accent colour.
//!
//! - [`Theme`], the Night and Blueprint looks of SDD 4.4, switched at run
//!   time with [`Renderer::set_theme`] (#108).
//!
//! - Text in the scene (#110): [`Renderer::draw_text`] draws [`TextItem`]s
//!   from baked multi-channel signed distance field atlases of IBM Plex Sans
//!   and Mono over the map ([`text`]).
//!
//! - Labels (#111): with a label source set
//!   ([`MapRenderer::set_label_source`]) each frame places the zoom level's
//!   labels through [`atlas_scene::labels`] and draws them as text
//!   ([`labels`]).
//!
//! - The 2D map (SDD 17.4, #115): [`Projection::TopDown`], the renderer's
//!   flatness ([`Renderer::set_flat`]) and [`ModeSwitch`], the 300 ms
//!   switch between the two.
//!
//! - Low-power mode (SDD 17.3, #116): [`detect_low_power`] reads the adapter,
//!   [`LowPower`] holds the setting and the reason and switches the map to
//!   2D, no bloom, no MSAA and 30 frames per second, and back.
//!
//! - Ribbons (#437): [`Renderer::set_ribbons`] draws the highway records
//!   of `atlas_scene::ribbons` as strips along curves evaluated in the
//!   vertex shader, coloured by kind, styled by confidence, with direction
//!   pulses ([`Renderer::set_ribbon_pulses`]) that become static arrows
//!   under reduced motion. [`synthetic::synthetic_ribbons`] is the seeded
//!   workload.
//!
//! - [`Animations`], the one clock every map animation runs from, and
//!   [`FramePacer`], the frame-rate cap: with nothing moving the loop stops
//!   drawing (SDD 18.5 "Idle"; [`Renderer::needs_frame`]).
//!
//! The library never names a windowing crate: the desktop shell passes a Tauri
//! window and the viewer example passes a winit window, both through
//! [`RenderWindow`].

#[cfg(not(target_arch = "wasm32"))]
pub mod adapters;
mod camera;
mod clock;
pub mod governor;
mod instance;
pub mod labels;
pub mod low_power;
mod map;
mod pacer;
mod renderer;
mod surface_state;
pub mod synthetic;
pub mod text;
mod theme;
mod view_mode;
pub mod viewer;

/// Cross-fade side of a batch, from `atlas-scene`: [`BuildingBatch::fade`].
pub use atlas_scene::BatchFade;
/// The building shapes, from `atlas-scene`: [`BuildingBatch::shape`] names one.
pub use atlas_scene::Shape;
pub use camera::camera_relative;
pub use camera::{MapCamera, Projection};
pub use clock::{
    AnimId, Animations, FLAT_TWEEN_MS, LENS_TWEEN_MS, MonotonicClock, Tween, ease_in_out,
};
pub use governor::{Governor, GovernorEvent, QualityLevel, RibbonDetail};
pub use instance::{
    BlockInstance, BlockRole, BuildingInstance, PLOT_INSET, building_flags, pack_rgba,
};
pub use low_power::{
    LowPower, LowPowerEvent, LowPowerParts, LowPowerReason, LowPowerSetting,
    detect as detect_low_power,
};
pub use map::{
    FADE_ANIM, FLOORS_ANIM, MapFrameStats, MapRenderer, PickResult, ZOOM_SETTLE_ANIM, pick_batches,
    scene_height, view_of,
};
pub use pacer::{FrameCap, FramePacer};
pub use renderer::{
    AcquiredSurface, AntiAliasing, BLOOM_INTENSITY, BLOOM_KNEE, BLOOM_THRESHOLD, Bloom, BufferId,
    BuildingBatch, FrameSkip, FrameStats, HDR_FORMAT, KNEE, MSAA_SAMPLES, PICK_MAX_DRAWS,
    PICK_SLOTS, PhysicalSize, PickMode, PresentFrame, PresentModePref, QualityListener,
    RIBBON_FLAT_OPACITY, RIBBON_MAX_DRAWS, RIBBON_SEGMENTS, RIBBON_VERTICES, RawPick, RenderCaps,
    RenderError, RenderQuality, RenderTarget, RenderWindow, Renderer, RendererOptions,
    RibbonLayout, SurfaceLink, ToneMap, bloom_bytes, level_sizes, pick_matrix, ribbon_is_broken,
    target_bytes, tone_map,
};
pub use surface_state::{SurfaceAction, SurfaceStatus, surface_action};
pub use text::{FontFace, TextAlign, TextAnchor, TextItem};
pub use theme::{MapStyle, Theme, ThemeId, parse_hex};
pub use view_mode::ModeSwitch;

/// Night theme ground colour, `#070B18` (SDD 4.4), as sRGB bytes.
pub const NIGHT_GROUND_SRGB: [u8; 3] = Theme::night().ground;

/// Re-exported so callers can name adapter details without depending on wgpu
/// directly.
pub use wgpu::{
    AdapterInfo, Backends, CompositeAlphaMode, PowerPreference, PresentMode, TextureFormat,
};
