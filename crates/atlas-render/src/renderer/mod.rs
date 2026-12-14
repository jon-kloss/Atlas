//! The wgpu renderer: device, surface or offscreen target, pipelines and the
//! per-frame encode.
//!
//! - `device`: adapter, device and limits ([`Renderer::new`]).
//! - `target`: window surface or offscreen texture, depth, resize, acquire
//!   and present, [`SurfaceLink`].
//! - `frame`: [`BuildingBatch`], the per-frame encode, [`FrameStats`].
//! - `buffers`: instance buffers and [`BufferId`].
//! - `timing`: GPU timestamp queries.
//! - `floors`: the floor table texture the facade floors read (#107).
//! - `mesh`: the shape meshes in one vertex and index buffer.
//! - `quality`: [`RenderCaps`], [`RenderQuality`] and the tone-map curve
//!   (#113).
//! - `passes::scene`: the map pass, its pipelines and uniforms.
//! - `passes::bloom`: Night's bloom on the HDR scene target (#114).
//! - `passes::post`: the tone map from the HDR scene target (#113), adding
//!   the bloom.
//! - `passes::text`: the text pass over the output (#110).
//! - `passes::pick`: the pick pass and its read-back (#109).
//! - `passes::ribbons`: highways as strips along curves (#437).

mod buffers;
mod device;
mod floors;
mod frame;
mod mesh;
mod passes;
mod quality;
mod target;
mod timing;

use std::fmt;

use wgpu::rwh::{HasDisplayHandle, HasWindowHandle};

pub use buffers::BufferId;
pub(crate) use frame::Stopwatch;
pub use frame::{BuildingBatch, FrameSkip, FrameStats};
pub use passes::bloom::{BLOOM_INTENSITY, BLOOM_KNEE, BLOOM_THRESHOLD, bloom_bytes, level_sizes};
pub use passes::pick::{PICK_MAX_DRAWS, PICK_SLOTS, PickMode, RawPick, pick_matrix};
pub use passes::ribbons::{
    FLAT_OPACITY as RIBBON_FLAT_OPACITY, RIBBON_MAX_DRAWS, RIBBON_SEGMENTS, RIBBON_VERTICES,
    RibbonLayout, ribbon_is_broken,
};
pub use quality::{
    AntiAliasing, Bloom, HDR_FORMAT, KNEE, MSAA_SAMPLES, RenderCaps, RenderQuality, ToneMap,
    target_bytes, tone_map,
};
pub use target::{AcquiredSurface, PresentFrame, RenderTarget, SurfaceLink};

use crate::governor::{Governor, GovernorEvent, QualityLevel};
use buffers::InstanceBuffer;
use passes::bloom::BloomPass;
use passes::pick::PickPass;
use passes::post::PostPass;
use passes::ribbons::RibbonPass;
use passes::scene::ScenePass;
use passes::text::TextPass;
use target::{SceneTargets, Target};
use timing::GpuTimer;

/// Called with the rung the governor moved to.
pub type QualityListener = Box<dyn FnMut(QualityLevel) + Send>;

/// Anything the renderer can draw into: a Tauri window, a winit window, or
/// any other type that hands out raw window and display handles.
pub trait RenderWindow:
    HasWindowHandle + HasDisplayHandle + fmt::Debug + Send + Sync + 'static
{
}

impl<T> RenderWindow for T where
    T: HasWindowHandle + HasDisplayHandle + fmt::Debug + Send + Sync + 'static
{
}

/// A surface size in physical pixels. Never a logical size: HiDPI scaling
/// must not change the measured surface (decision 0002).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicalSize {
    pub width: u32,
    pub height: u32,
}

impl PhysicalSize {
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub(super) fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Requested display sync.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresentModePref {
    /// Wait for the display: `Fifo`, which every surface supports.
    #[default]
    Vsync,
    /// Do not wait: the first of `Immediate`, `Mailbox`, `Fifo` the surface
    /// offers.
    NoVsync,
}

impl PresentModePref {
    fn choose(self, available: &[wgpu::PresentMode]) -> wgpu::PresentMode {
        use wgpu::PresentMode as P;
        let order: &[P] = match self {
            Self::Vsync => &[P::Fifo],
            Self::NoVsync => &[P::Immediate, P::Mailbox, P::Fifo],
        };
        order
            .iter()
            .copied()
            .find(|m| available.contains(m))
            .unwrap_or(P::Fifo)
    }
}

/// Renderer options.
#[derive(Clone, Copy, Debug)]
pub struct RendererOptions {
    pub present_mode: PresentModePref,
    pub power_preference: wgpu::PowerPreference,
    /// Backends to try. The `WGPU_BACKEND` environment variable overrides it.
    pub backends: wgpu::Backends,
    /// Time the map pass on the GPU with timestamp queries, when the adapter
    /// offers `Features::TIMESTAMP_QUERY` (see
    /// [`Renderer::gpu_timing_supported`]). Read with
    /// [`Renderer::finish_frame`]. Off by default.
    pub gpu_timing: bool,
    /// HDR, anti-aliasing (#113) and bloom (#114), reduced to what the
    /// adapter offers; the governor steps down from it, never above it.
    /// Default [`RenderQuality::HIGH`].
    pub quality: RenderQuality,
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            present_mode: PresentModePref::Vsync,
            power_preference: wgpu::PowerPreference::HighPerformance,
            backends: wgpu::Backends::all(),
            gpu_timing: false,
            quality: RenderQuality::HIGH,
        }
    }
}

/// Why the renderer could not start or read back.
#[derive(Debug)]
pub enum RenderError {
    CreateSurface(wgpu::CreateSurfaceError),
    NoAdapter(wgpu::RequestAdapterError),
    RequestDevice(wgpu::RequestDeviceError),
    /// The surface reports no usable texture format for this adapter.
    UnsupportedSurface,
    /// [`Renderer::read_pixels`] was called on a window target.
    NotOffscreen,
    /// Mapping the read-back buffer failed.
    ReadBack(String),
    /// Waiting for the GPU failed.
    Poll(String),
    /// The requested target is larger than the adapter allows.
    TargetTooLarge {
        requested: PhysicalSize,
        /// The adapter's `max_texture_dimension_2d`.
        max: u32,
    },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateSurface(e) => write!(f, "could not create the window surface: {e}"),
            Self::NoAdapter(e) => write!(f, "no graphics adapter: {e}"),
            Self::RequestDevice(e) => write!(f, "could not open the graphics device: {e}"),
            Self::UnsupportedSurface => f.write_str("the surface offers no texture format"),
            Self::NotOffscreen => f.write_str("read_pixels needs an offscreen target"),
            Self::ReadBack(e) => write!(f, "pixel read-back failed: {e}"),
            Self::Poll(e) => write!(f, "waiting for the GPU failed: {e}"),
            Self::TargetTooLarge { requested, max } => write!(
                f,
                "target {}x{} exceeds the adapter limit of {max} pixels per side",
                requested.width, requested.height
            ),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CreateSurface(e) => Some(e),
            Self::NoAdapter(e) => Some(e),
            Self::RequestDevice(e) => Some(e),
            _ => None,
        }
    }
}

/// The renderer. Create one per window (or one offscreen), upload instance
/// buffers, then call [`Renderer::render`] whenever something changed.
pub struct Renderer {
    instance: wgpu::Instance,
    adapter_info: wgpu::AdapterInfo,
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: Target,
    size: PhysicalSize,
    /// The adapter's `max_texture_dimension_2d`.
    max_dimension: u32,
    present_mode: Option<wgpu::PresentMode>,
    /// The surface texture format and alpha mode configured, `None` offscreen.
    surface_format: Option<wgpu::TextureFormat>,
    alpha_mode: Option<wgpu::CompositeAlphaMode>,
    /// The format pipelines render into (the sRGB view of the surface).
    color_format: wgpu::TextureFormat,
    /// What the adapter offers (#113).
    caps: RenderCaps,
    /// The quality asked for ([`Renderer::set_quality`]): the ceiling of
    /// the governor's ladder.
    requested: RenderQuality,
    /// The quality drawn: the requested one at the governor's rung,
    /// reduced to `caps`.
    quality: RenderQuality,
    /// Steps the quality down and up from frame times (#114).
    governor: Governor,
    /// Told of every rung the governor moves to (the status area).
    on_quality: Option<QualityListener>,
    /// Depth, multisampled colour and the HDR texture, as `quality` needs.
    scene_targets: SceneTargets,
    /// The map pass: pipelines, uniforms, mesh.
    scene: ScenePass,
    /// The tone map, with HDR only.
    post: Option<PostPass>,
    /// The bloom chain (#114). Made with the device; built with HDR and
    /// bloom on.
    bloom: BloomPass,
    /// The text pass, created with the first text to draw.
    text: Option<TextPass>,
    /// The text set by [`Renderer::draw_text`], laid out.
    placed_text: crate::text::PlacedText,
    text_scale: f32,
    /// The output has no sRGB view: whoever writes it last (the tone-map
    /// pass with HDR, else the scene shader) encodes sRGB, and so does text.
    encode_srgb: bool,
    buffers: Vec<Option<InstanceBuffer>>,
    /// Bumped on every upload so a stale [`BufferId`] never names a reused slot.
    next_generation: u32,
    lens_blend: f32,
    /// Facade floors, 0 off to 1 fully drawn (#107).
    floors_factor: f32,
    /// 0 draws the 3D map, 1 the flat 2D map (SDD 17.4).
    flat: f32,
    /// The look every frame is drawn in (#108).
    theme: crate::Theme,
    gpu_timer: Option<GpuTimer>,
    /// The pick pass, created with the first pick (#109).
    pick: Option<PickPass>,
    /// Pick words drawn hovered and selected (#109), 0 for none.
    highlight: [u32; 2],
    /// Frames drawn so far (skipped frames are not counted).
    frames_drawn: u64,
    /// The ribbon pass (#437), created with the first ribbons.
    ribbons: Option<RibbonPass>,
    /// Direction pulses asked for: a focus or a tool is active (#437).
    ribbon_pulses: bool,
    /// Pulses move; off under reduced motion, where they are static arrows.
    ribbon_motion: bool,
    /// The animation clock of the frame, ms: the pulses' time value.
    clock_ms: f64,
    /// Ribbons handed to the last `set_ribbons`, before the cut to 150.
    ribbons_offered: u32,
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("adapter", &self.adapter_info.name)
            .field("backend", &self.adapter_info.backend)
            .field("size", &self.size)
            .field("present_mode", &self.present_mode)
            .finish_non_exhaustive()
    }
}
impl Renderer {
    /// The adapter in use, for benchmark reports.
    #[must_use]
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    /// The present mode actually configured, or `None` offscreen.
    #[must_use]
    pub fn present_mode(&self) -> Option<wgpu::PresentMode> {
        self.present_mode
    }

    /// The surface texture format configured, or `None` offscreen. The
    /// pipelines may render into an sRGB view of it, see
    /// [`Renderer::color_format`].
    #[must_use]
    pub fn surface_format(&self) -> Option<wgpu::TextureFormat> {
        self.surface_format
    }

    /// The surface alpha mode configured, or `None` offscreen. `Opaque`
    /// whenever the surface offers it; `Auto` means wgpu chose.
    #[must_use]
    pub fn alpha_mode(&self) -> Option<wgpu::CompositeAlphaMode> {
        self.alpha_mode
    }

    /// Current target size in physical pixels.
    #[must_use]
    pub fn size(&self) -> PhysicalSize {
        self.size
    }

    /// The adapter's largest texture side, in pixels.
    #[must_use]
    pub fn max_texture_dimension(&self) -> u32 {
        self.max_dimension
    }

    /// The colour format the pipelines render into.
    #[must_use]
    pub fn color_format(&self) -> wgpu::TextureFormat {
        self.color_format
    }

    /// What the adapter offers: HDR and MSAA support, probed at start-up.
    #[must_use]
    pub fn caps(&self) -> RenderCaps {
        self.caps
    }

    /// The quality frames are drawn at: the requested one at the
    /// governor's rung, reduced to [`Renderer::caps`], without bloom in
    /// Blueprint.
    #[must_use]
    pub fn quality(&self) -> RenderQuality {
        self.quality
    }

    /// The quality last asked for with [`Renderer::set_quality`] (or the
    /// options): the governor never draws above it.
    #[must_use]
    pub fn requested_quality(&self) -> RenderQuality {
        self.requested
    }

    /// The governor's rung (#114), for the status area and reports.
    #[must_use]
    pub fn quality_level(&self) -> QualityLevel {
        self.governor.level()
    }

    /// The governor, read only.
    #[must_use]
    pub fn governor(&self) -> &Governor {
        &self.governor
    }

    /// Asks for another quality from the next frame on and returns the one
    /// actually drawn (reduced to [`Renderer::caps`]). It is also the
    /// ceiling of the governor's ladder, which starts again at its top: the
    /// user's bloom setting (SDD 17.5) is `requested.bloom`. A change
    /// rebuilds the scene targets and pipelines, so it is for settings, not
    /// per frame. Mark the view dirty so the next frame is drawn.
    pub fn set_quality(&mut self, requested: RenderQuality) -> RenderQuality {
        self.requested = requested;
        let (ceiling, floor) = self.ladder_range();
        self.governor = Governor::new(ceiling, floor);
        self.apply_quality()
    }

    /// The quality drawn at `level`: the request capped by the rung,
    /// reduced to the adapter, and without bloom in Blueprint (SDD 4.4).
    fn drawn_at(&self, level: QualityLevel) -> RenderQuality {
        let mut q = level.limit(self.requested).clamp(self.caps);
        if self.theme.style != crate::MapStyle::Glass {
            q.bloom = quality::Bloom::Off;
        }
        q
    }

    /// The rungs the governor moves between for the requested quality on
    /// this adapter in this theme: only rungs that change what is drawn.
    fn ladder_range(&self) -> (QualityLevel, QualityLevel) {
        QualityLevel::range(|l| self.drawn_at(l))
    }

    /// Draws at the governor's rung from the next frame: rebuilds what the
    /// new quality needs. Returns the quality drawn.
    fn apply_quality(&mut self) -> RenderQuality {
        let quality = self.drawn_at(self.governor.level());
        if quality != self.quality {
            let rebuild =
                quality.samples() != self.quality.samples() || quality.hdr != self.quality.hdr;
            self.quality = quality;
            if rebuild {
                self.scene
                    .rebuild(&self.device, self.scene_format(), quality.samples());
                let format = self.scene_format();
                if let Some(ribbons) = self.ribbons.as_mut() {
                    ribbons.rebuild(&self.device, format, quality.samples());
                }
            }
            self.recreate_scene_targets();
        }
        quality
    }

    /// Calls `listener` with every rung the governor moves to (the status
    /// area's quality readout). Replaces any earlier listener.
    pub fn on_quality_change(&mut self, listener: QualityListener) {
        self.on_quality = Some(listener);
    }

    /// Feeds the governor one frame drawn at clock time `now_ms`,
    /// `frame_ms` after the previous one while the loop drew continuously
    /// (the CPU frame interval, as the frame benchmark records it). On a
    /// step the quality changes from the next frame and the listener is
    /// called; on [`GovernorEvent::Ribbons`] the ribbon detail changes
    /// from the next frame (#437); on [`GovernorEvent::ProposeLowPower`]
    /// nothing changes here,
    /// the caller proposes low-power mode (#116). Mark the view dirty after
    /// a step so the change is drawn. Under a frame-rate cap below 45 (SDD
    /// 17.5's 30) the cap sets the interval, not the GPU: call
    /// [`Renderer::note_idle`] instead.
    pub fn note_frame(&mut self, now_ms: f64, frame_ms: f64) -> Option<GovernorEvent> {
        self.governor.set_ribbons_shown(self.ribbon_count() > 0);
        self.governor
            .set_pulses_wanted(self.ribbon_pulses && self.ribbon_motion);
        let event = self.governor.on_frame(now_ms, frame_ms)?;
        if let GovernorEvent::StepDown(level) | GovernorEvent::StepUp(level) = event {
            self.apply_quality();
            if let Some(listener) = self.on_quality.as_mut() {
                listener(level);
            }
        }
        Some(event)
    }

    /// The loop stopped drawing: idle time does not count towards the
    /// governor, so call this whenever a loop turn draws nothing, and do not
    /// pass the interval across it to [`Renderer::note_frame`].
    pub fn note_idle(&mut self) {
        self.governor.idle();
    }

    /// The colour format the scene pass draws into: the HDR format, or the
    /// output format when HDR is off.
    fn scene_format(&self) -> wgpu::TextureFormat {
        if self.quality.hdr {
            HDR_FORMAT
        } else {
            self.color_format
        }
    }

    /// Lens blend factor: 0.0 draws set `a` of every instance, 1.0 set `b`.
    pub fn set_lens_blend(&mut self, blend: f32) {
        self.lens_blend = blend.clamp(0.0, 1.0);
    }

    #[must_use]
    pub fn lens_blend(&self) -> f32 {
        self.lens_blend
    }

    /// How flat the map is drawn: 0.0 is the 3D map, 1.0 the 2D map, where
    /// every building lies at its footprint and height shows as shade (SDD
    /// 17.4). Between, during the transition, heights shrink and the shade
    /// fades in. Pair 1.0 with [`Projection::TopDown`](crate::Projection);
    /// [`ModeSwitch`](crate::ModeSwitch) drives both.
    /// [`MapRenderer`](crate::MapRenderer) sets it from its clock on every frame
    /// ([`Renderer::apply_animations`]); with it, use
    /// [`Animations::set_flat`](crate::Animations::set_flat) or
    /// [`Animations::start_flat`](crate::Animations::start_flat) instead.
    pub fn set_flat(&mut self, flat: f32) {
        self.flat = if flat.is_finite() {
            flat.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    #[must_use]
    pub fn flat(&self) -> f32 {
        self.flat
    }

    /// How strongly facade floors are drawn: 0.0 not at all (zoom levels 1
    /// to 3, where the shader skips the floor lookup), 1.0 fully (Symbols
    /// and Code levels, SDD 4.2). Values between fade them in.
    pub fn set_floors_factor(&mut self, factor: f32) {
        self.floors_factor = factor.clamp(0.0, 1.0);
    }

    #[must_use]
    pub fn floors_factor(&self) -> f32 {
        self.floors_factor
    }

    /// Writes floor table words (`atlas_scene::floors`, #99) at word
    /// `offset`, as a `SceneDiff::Floors` carries them. The table texture
    /// grows as needed up to the adapter's `max_texture_dimension_2d` rows
    /// of 2048 words; words past that are dropped with a logged error.
    pub fn write_floors(&mut self, offset: u32, words: &[u32]) {
        self.scene
            .write_floors(&self.device, &self.queue, self.max_dimension, offset, words);
    }

    /// Words the floor table texture can hold now (it grows on write).
    #[must_use]
    pub fn floor_capacity(&self) -> u64 {
        u64::from(self.scene.floor_rows()) * u64::from(floors::TABLE_WIDTH)
    }

    /// Reads the whole floor table texture back, for tests. Blocks until the
    /// GPU is done.
    ///
    /// # Errors
    /// [`RenderError::ReadBack`] when the copy or the mapping fails.
    pub fn read_floors(&self) -> Result<Vec<u32>, RenderError> {
        self.scene
            .read_floors(&self.device, &self.queue)
            .map_err(RenderError::ReadBack)
    }

    /// Switches the look from the next frame on. Only the shared uniforms
    /// change, which every frame rewrites anyway: no buffer is uploaded
    /// again. Sequential lens colours depend on the theme, so the caller
    /// also hands [`Theme::ramps`](crate::Theme::ramps) to the scene worker
    /// and applies the lens set it sends back. Mark the view dirty so the
    /// next frame is drawn.
    ///
    /// Blueprint has no bloom: its bloom chain is dropped and the
    /// governor's ladder starts below the bloom rungs; back in Night both
    /// return (#114).
    pub fn set_theme(&mut self, theme: &crate::Theme) {
        let style_changed = theme.style != self.theme.style;
        self.theme = *theme;
        if style_changed {
            let (ceiling, floor) = self.ladder_range();
            self.governor.set_range(ceiling, floor);
            self.apply_quality();
        }
    }

    /// Draws the instances carrying pick word `hover` towards the theme's
    /// accent colour and those carrying `selected` in it, from the next
    /// frame on (#109); 0 for none. Mark the view dirty.
    pub fn set_highlight(&mut self, hover: u32, selected: u32) {
        self.highlight = [hover, selected];
    }

    /// The pick words drawn hovered and selected.
    #[must_use]
    pub fn highlight(&self) -> (u32, u32) {
        (self.highlight[0], self.highlight[1])
    }

    /// The theme frames are drawn in.
    #[must_use]
    pub fn theme(&self) -> &crate::Theme {
        &self.theme
    }

    /// Whether the loop should draw a frame at `now_ms`: something changed
    /// (`dirty`: input, resize, new data) or an animation still runs. When
    /// false the loop draws nothing (SDD 18.5 "Idle").
    #[must_use]
    pub fn needs_frame(&self, animations: &crate::Animations, now_ms: f64, dirty: bool) -> bool {
        dirty || animations.active(now_ms) || self.pulses_move(animations)
    }

    /// Takes the animated values for a frame sampled at `now_ms` from the
    /// clock: the lens blend, the 2D flatness, and the pulses' time value
    /// and whether they move (not under reduced motion).
    pub fn apply_animations(&mut self, animations: &crate::Animations, now_ms: f64) {
        self.set_lens_blend(animations.lens_blend(now_ms));
        self.set_flat(animations.flat(now_ms));
        self.clock_ms = now_ms;
        self.ribbon_motion = !animations.reduced_motion();
    }

    /// Draws `ribbons` from the next frame on, replacing the previous set
    /// (#437): highway instance records of `atlas_scene::ribbons`, strongest
    /// first as a [`RibbonSet`](atlas_scene::ribbons::RibbonSet) holds them.
    /// At most 150 are kept (SDD 19); an empty slice clears them. The pass
    /// is created, and its pipelines compiled, with the first ribbons. Mark
    /// the view dirty.
    pub fn set_ribbons(&mut self, ribbons: &[atlas_scene::ribbons::Ribbon]) {
        if ribbons.is_empty() && self.ribbons.is_none() {
            return;
        }
        let format = self.scene_format();
        let samples = self.quality.samples();
        let device = &self.device;
        let pass = self
            .ribbons
            .get_or_insert_with(|| RibbonPass::new(device, format, samples));
        self.ribbons_offered = ribbons.len() as u32;
        pass.set(&self.device, &self.queue, RibbonLayout::new(ribbons));
        self.governor.set_ribbons_shown(self.ribbon_count() > 0);
        // A new set starts at full detail.
        self.governor.reset_ribbons();
    }

    /// Ribbons handed to the last [`Renderer::set_ribbons`], before the cut
    /// to 150: what the frame benchmark checks against the cap.
    #[must_use]
    pub fn ribbons_offered(&self) -> u32 {
        self.ribbons_offered
    }

    /// The ribbons held, in the order drawn (solid, then dashed and dotted).
    #[must_use]
    pub fn ribbons(&self) -> &[atlas_scene::ribbons::Ribbon] {
        self.ribbons
            .as_ref()
            .map_or(&[], |r| r.layout().ribbons.as_slice())
    }

    /// Ribbons held (at most 150).
    #[must_use]
    pub fn ribbon_count(&self) -> u32 {
        self.ribbons().len() as u32
    }

    /// Ribbons a frame draws at the ribbon detail in force.
    #[must_use]
    pub fn ribbons_drawn(&self) -> u32 {
        self.ribbons.as_ref().map_or(0, |r| {
            r.layout()
                .ranges(self.governor.ribbon_detail())
                .iter()
                .map(|x| x.end - x.start)
                .sum()
        })
    }

    /// Direction pulses on ribbons, from the next frame (#437): on while a
    /// focus or a tool is active, off for highways at rest, so an idle map
    /// still draws nothing. They move with the animation clock; with
    /// reduced motion they are static arrows and ask for no frames.
    pub fn set_ribbon_pulses(&mut self, on: bool) {
        if on && !self.ribbon_pulses {
            // A new focus starts with moving pulses.
            self.governor.reset_ribbons();
        }
        self.ribbon_pulses = on;
    }

    #[must_use]
    pub fn ribbon_pulses(&self) -> bool {
        self.ribbon_pulses
    }

    /// Whether pulses move on screen: asked for, ribbons held, the governor
    /// keeps them, and motion is not reduced. Then every frame is drawn.
    #[must_use]
    pub fn pulses_move(&self, animations: &crate::Animations) -> bool {
        self.ribbon_pulses
            && !animations.reduced_motion()
            && self.governor.ribbon_detail().pulses()
            && self.ribbon_count() > 0
    }
}

pub(super) fn log_error(message: &str) {
    // No logging dependency yet; stderr is enough for the M0 renderer.
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("atlas-render: {message}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&format!("atlas-render: {message}").into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_mode_choice() {
        use wgpu::PresentMode as P;
        assert_eq!(
            PresentModePref::Vsync.choose(&[P::Immediate, P::Fifo]),
            P::Fifo
        );
        assert_eq!(
            PresentModePref::NoVsync.choose(&[P::Fifo, P::Mailbox]),
            P::Mailbox
        );
        assert_eq!(
            PresentModePref::NoVsync.choose(&[P::Fifo, P::Mailbox, P::Immediate]),
            P::Immediate
        );
        assert_eq!(PresentModePref::NoVsync.choose(&[P::Fifo]), P::Fifo);
    }
}
