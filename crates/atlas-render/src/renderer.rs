//! The wgpu renderer: device, surface or offscreen target, pipelines and the
//! per-frame encode.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4};
use wgpu::rwh::{HasDisplayHandle, HasWindowHandle};
use wgpu::util::DeviceExt;

use crate::camera::{MapCamera, camera_relative};
use crate::instance::{BlockInstance, BlockRole, BuildingInstance, PLOT_INSET};
use crate::surface_state::{SurfaceAction, SurfaceStatus, surface_action};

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

/// Where frames go.
#[derive(Clone)]
pub enum RenderTarget {
    /// A window. The renderer keeps the handle so it can create the surface
    /// again if it is lost.
    Window(Arc<dyn RenderWindow>),
    /// A texture of the requested size, read back with
    /// [`Renderer::read_pixels`].
    Offscreen,
    /// A canvas in a web page (WebAssembly only). The renderer draws through
    /// WebGPU where the browser offers a working adapter and through WebGL2
    /// otherwise; [`Renderer::adapter_info`] says which (`backend`).
    #[cfg(target_arch = "wasm32")]
    Canvas(web_sys::HtmlCanvasElement),
}

impl fmt::Debug for RenderTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Window(w) => f.debug_tuple("Window").field(w).finish(),
            Self::Offscreen => f.write_str("Offscreen"),
            #[cfg(target_arch = "wasm32")]
            Self::Canvas(_) => f.write_str("Canvas"),
        }
    }
}

/// What a window surface is created from, kept so a lost surface can be
/// created again.
#[derive(Clone)]
enum SurfaceSource {
    Window(Arc<dyn RenderWindow>),
    #[cfg(target_arch = "wasm32")]
    Canvas(web_sys::HtmlCanvasElement),
}

impl SurfaceSource {
    fn target(&self) -> wgpu::SurfaceTarget<'static> {
        match self {
            Self::Window(w) => wgpu::SurfaceTarget::Window(Box::new(w.clone())),
            #[cfg(target_arch = "wasm32")]
            Self::Canvas(c) => wgpu::SurfaceTarget::Canvas(c.clone()),
        }
    }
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

    fn is_empty(self) -> bool {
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
}

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            present_mode: PresentModePref::Vsync,
            power_preference: wgpu::PowerPreference::HighPerformance,
            backends: wgpu::Backends::all(),
            gpu_timing: false,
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

/// Handle to an instance buffer uploaded with [`Renderer::upload_instances`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferId {
    slot: u32,
    generation: u32,
}

/// One draw: a range of instances from one uploaded buffer, positioned
/// relative to `origin` (world cells, `f64`). The buffer decides what is
/// drawn: buildings from [`Renderer::upload_instances`], blocks or plates
/// from [`Renderer::upload_blocks`].
///
/// Many batches may share one buffer; consecutive batches on the same buffer
/// do not rebind it.
#[derive(Clone, Debug, PartialEq)]
pub struct BuildingBatch {
    pub buffer: BufferId,
    pub origin: DVec3,
    pub instances: Range<u32>,
}

/// Why a frame was not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSkip {
    /// The surface has zero width or height (for example, minimised).
    ZeroSize,
    /// The window is hidden.
    Occluded,
    /// Acquiring the next texture timed out.
    Timeout,
    /// The surface was reconfigured; draw again.
    Reconfigured,
    /// The surface was lost and created again; draw again.
    Recreated,
    /// The surface was lost and could not be created again (logged). Drawing
    /// again will not help until the window changes; do not redraw in a loop.
    SurfaceLost,
    /// wgpu reported a validation error while acquiring the texture.
    Validation,
    /// The last size given to [`Renderer::resize`] exceeds the adapter's
    /// texture limit. The old target is kept; drawing resumes on the next
    /// valid resize.
    Oversize,
}

/// What one call to [`Renderer::render`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Building instances drawn (buildings plus merged blocks, decision 0004).
    /// Ground and plates are not counted.
    pub instances: u32,
    /// Plate instances drawn ([`BlockRole::Plate`]). Not building instances;
    /// their draws count in `draw_calls`.
    pub plate_instances: u32,
    /// Every draw call issued, ground included.
    pub draw_calls: u32,
    /// CPU time to write the uniforms, encode the pass and submit it, in
    /// milliseconds. Acquiring and presenting the surface texture are not
    /// included. Measured with
    /// `std::time::Instant` on native targets and `performance.now()` on
    /// WebAssembly, whose resolution the browser sets.
    pub cpu_encode_ms: f64,
    /// Time spent getting the surface texture, in milliseconds. With vsync
    /// this is where a thread that draws faster than the display waits
    /// (#50). Zero for an offscreen target.
    pub acquire_ms: f64,
    /// Time spent presenting the surface texture (and reconfiguring the
    /// surface when acquiring asked for it), in milliseconds.
    pub present_ms: f64,
    /// `Some` when nothing was drawn; the counts above are then zero.
    pub skipped: Option<FrameSkip>,
}

impl FrameStats {
    fn skipped(reason: FrameSkip) -> Self {
        Self {
            skipped: Some(reason),
            ..Self::default()
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Stopwatch(std::time::Instant);
#[cfg(not(target_arch = "wasm32"))]
impl Stopwatch {
    fn start() -> Self {
        Self(std::time::Instant::now())
    }
    fn ms(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// `performance.now()` in the browser, in milliseconds; its resolution is
/// set by the browser (coarse in WebKit unless the page is cross-origin
/// isolated). 0.0 outside a window context.
#[cfg(target_arch = "wasm32")]
fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

#[cfg(target_arch = "wasm32")]
struct Stopwatch(f64);
#[cfg(target_arch = "wasm32")]
impl Stopwatch {
    fn start() -> Self {
        Self(now_ms())
    }
    fn ms(&self) -> f64 {
        now_ms() - self.0
    }
}

/// Uniforms shared by every draw. Layout matches `Globals` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
    params: [f32; 4],
    ground: [f32; 4],
}

/// Per-draw uniform: batch origin minus camera eye.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawUniform {
    offset: [f32; 4],
}

/// Unit box without a bottom face: position, normal.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MeshVertex {
    position: [f32; 3],
    normal: [f32; 3],
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Room for at least this many draws before the per-draw buffer grows.
const INITIAL_DRAW_SLOTS: u64 = 256;

fn box_mesh() -> (Vec<MeshVertex>, Vec<u16>) {
    // Each face: normal and four corners, counter-clockwise seen from outside.
    let faces: [([f32; 3], [[f32; 3]; 4]); 5] = [
        // top
        (
            [0.0, 0.0, 1.0],
            [
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
        ),
        // south (-y)
        (
            [0.0, -1.0, 0.0],
            [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
        ),
        // east (+x)
        (
            [1.0, 0.0, 0.0],
            [
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.0, 1.0, 1.0],
                [1.0, 0.0, 1.0],
            ],
        ),
        // north (+y)
        (
            [0.0, 1.0, 0.0],
            [
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
            ],
        ),
        // west (-x)
        (
            [-1.0, 0.0, 0.0],
            [
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
        ),
    ];
    let mut vertices = Vec::with_capacity(20);
    let mut indices = Vec::with_capacity(30);
    for (normal, corners) in faces {
        let base = vertices.len() as u16;
        for position in corners {
            vertices.push(MeshVertex { position, normal });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (vertices, indices)
}

/// The surface format, the view format pipelines render into, and whether the
/// shader must encode sRGB itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FormatChoice {
    format: wgpu::TextureFormat,
    view_format: wgpu::TextureFormat,
    shader_encodes_srgb: bool,
}

/// Prefers an sRGB surface format. Otherwise uses the first format with an
/// sRGB view when the adapter allows surface view formats (GL does not).
/// Otherwise renders into the plain format and encodes sRGB in the shader,
/// except for float formats, which take linear values.
fn choose_surface_format(
    formats: &[wgpu::TextureFormat],
    view_formats_supported: bool,
) -> Option<FormatChoice> {
    use wgpu::TextureFormat as F;
    if let Some(&f) = formats.iter().find(|f| f.remove_srgb_suffix() != **f) {
        return Some(FormatChoice {
            format: f,
            view_format: f,
            shader_encodes_srgb: false,
        });
    }
    let first = *formats.first()?;
    let srgb = first.add_srgb_suffix();
    if srgb != first && view_formats_supported {
        return Some(FormatChoice {
            format: first,
            view_format: srgb,
            shader_encodes_srgb: false,
        });
    }
    let is_float = matches!(first, F::Rgba16Float | F::Rgba32Float | F::Rg11b10Ufloat);
    Some(FormatChoice {
        format: first,
        view_format: first,
        shader_encodes_srgb: !is_float,
    })
}

/// The map is the bottom layer of the window (SDD 18.8): anything drawn over
/// it, such as a transparent webview, does its own blending. So the surface is
/// opaque whenever the surface offers it; otherwise `Auto` lets wgpu pick.
fn choose_alpha_mode(available: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    if available.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        wgpu::CompositeAlphaMode::Auto
    }
}

fn srgb_to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn ground_linear() -> [f64; 3] {
    let [r, g, b] = crate::NIGHT_GROUND_SRGB;
    [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b)]
}

/// The surface, shareable with a [`SurfaceLink`]. On WebAssembly nothing
/// crosses threads (wgpu's surface is not `Send` there), so the `Arc` is only
/// shared ownership.
#[cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]
fn shared_surface(surface: wgpu::Surface<'static>) -> Arc<wgpu::Surface<'static>> {
    Arc::new(surface)
}

/// Acquires and presents a window surface from a thread other than the
/// renderer's (#50). From [`Renderer::surface_link`].
#[derive(Clone)]
pub struct SurfaceLink {
    surface: Arc<wgpu::Surface<'static>>,
    queue: wgpu::Queue,
}

impl SurfaceLink {
    /// Waits for the next surface texture, however long the display makes
    /// it wait. Hand the result to [`Renderer::render_acquired`].
    #[must_use]
    pub fn acquire(&self) -> AcquiredSurface {
        AcquiredSurface(self.surface.get_current_texture())
    }

    /// Presents a frame [`Renderer::render_acquired`] drew. Returns whether
    /// the owner must call [`Renderer::reconfigure`] now.
    #[must_use]
    pub fn present(&self, frame: PresentFrame) -> bool {
        self.queue.present(frame.texture);
        frame.reconfigure_after
    }
}

/// The result of [`SurfaceLink::acquire`]: a texture, or why there is none.
pub struct AcquiredSurface(wgpu::CurrentSurfaceTexture);

impl AcquiredSurface {
    /// The outcome, without the texture.
    #[must_use]
    pub fn status(&self) -> SurfaceStatus {
        SurfaceStatus::from_wgpu(&self.0)
    }
}

/// A drawn frame waiting to be presented by [`SurfaceLink::present`].
pub struct PresentFrame {
    texture: wgpu::SurfaceTexture,
    reconfigure_after: bool,
}

impl PresentFrame {
    /// The surface must be reconfigured once this frame is presented, so no
    /// other texture may be acquired before that.
    #[must_use]
    pub fn needs_reconfigure(&self) -> bool {
        self.reconfigure_after
    }
}

/// A texture to draw one frame into, from [`Renderer::acquire`].
struct Acquired {
    surface_texture: Option<wgpu::SurfaceTexture>,
    view: wgpu::TextureView,
    reconfigure_after_present: bool,
}

enum Target {
    Window {
        source: SurfaceSource,
        /// Shared with [`SurfaceLink`]s, which acquire and present from
        /// another thread (#50).
        surface: Arc<wgpu::Surface<'static>>,
        config: wgpu::SurfaceConfiguration,
    },
    Offscreen {
        texture: wgpu::Texture,
        view: wgpu::TextureView,
    },
}

/// What an uploaded buffer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BufferKind {
    Buildings,
    Blocks(BlockRole),
}

/// Timestamp queries around the map pass.
struct GpuTimer {
    query_set: wgpu::QuerySet,
    /// Resolved timestamps, copied to `readback` after each timed pass.
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Nanoseconds per timestamp tick.
    period_ns: f64,
    /// A timed pass was submitted since the last [`Renderer::finish_frame`].
    pending: bool,
    /// Non-blocking read-back slots, used on WebAssembly where waiting for
    /// the GPU is not possible (see [`Renderer::take_gpu_times`]). Empty on
    /// native targets, which use `readback` and [`Renderer::finish_frame`].
    ring: Vec<ReadSlot>,
}

/// State of one non-blocking timestamp read-back buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Free,
    /// Copied into and waiting for `map_async`, for this frame number.
    Pending(u64),
    /// Mapped and readable.
    Mapped(u64),
    /// Mapping failed; the slot is retired.
    Failed,
}

struct ReadSlot {
    buffer: wgpu::Buffer,
    state: Arc<std::sync::Mutex<SlotState>>,
}

/// Read-back slots for non-blocking GPU timing: frames whose timestamps are
/// still in flight when every slot is busy are not timed.
const GPU_TIME_SLOTS: usize = 8;

/// Bytes of two resolved timestamps.
const TIMESTAMP_BYTES: u64 = 2 * size_of::<u64>() as u64;

struct InstanceBuffer {
    buffer: wgpu::Buffer,
    len: u32,
    generation: u32,
    kind: BufferKind,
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
    depth_view: wgpu::TextureView,
    building_pipeline: wgpu::RenderPipeline,
    block_pipeline: wgpu::RenderPipeline,
    ground_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    draw_layout: wgpu::BindGroupLayout,
    draw_buffer: wgpu::Buffer,
    draw_bind_group: wgpu::BindGroup,
    draw_stride: u64,
    draw_slots: u64,
    draw_scratch: Vec<u8>,
    mesh_vertices: wgpu::Buffer,
    mesh_indices: wgpu::Buffer,
    mesh_index_count: u32,
    encode_srgb: bool,
    buffers: Vec<Option<InstanceBuffer>>,
    /// Bumped on every upload so a stale [`BufferId`] never names a reused slot.
    next_generation: u32,
    lens_blend: f32,
    gpu_timer: Option<GpuTimer>,
    /// Frames drawn so far (skipped frames are not counted).
    frames_drawn: u64,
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
    /// Opens a device and prepares `target` at `size` (physical pixels).
    ///
    /// A zero size is allowed; nothing is drawn until [`Renderer::resize`]
    /// gives a non-zero one.
    pub async fn new(
        target: RenderTarget,
        size: PhysicalSize,
        options: RendererOptions,
    ) -> Result<Self, RenderError> {
        let source = match &target {
            RenderTarget::Window(window) => Some(SurfaceSource::Window(window.clone())),
            RenderTarget::Offscreen => None,
            #[cfg(target_arch = "wasm32")]
            RenderTarget::Canvas(canvas) => Some(SurfaceSource::Canvas(canvas.clone())),
        };
        let mut desc = match &target {
            RenderTarget::Window(window) => {
                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
            }
            _ => wgpu::InstanceDescriptor::new_without_display_handle(),
        };
        desc.backends = options.backends;
        let desc = desc.with_env();
        // In a browser `navigator.gpu` can exist without a working adapter
        // (Chrome on Linux, some webviews): drop WebGPU then, so the WebGL2
        // backend is used instead.
        #[cfg(target_arch = "wasm32")]
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        #[cfg(not(target_arch = "wasm32"))]
        let instance = wgpu::Instance::new(desc);

        let surface = match &source {
            Some(source) => Some(
                instance
                    .create_surface(source.target())
                    .map_err(RenderError::CreateSurface)?,
            ),
            None => None,
        };

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: options.power_preference,
                force_fallback_adapter: false,
                compatible_surface: surface.as_ref(),
                ..Default::default()
            })
            .await
            .map_err(RenderError::NoAdapter)?;
        let adapter_info = adapter.get_info();
        let timing =
            options.gpu_timing && adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);

        // WebGL2 cannot meet wgpu's default limits; ask only for what WebGL2
        // guarantees, at the adapter's texture size. Native targets keep the
        // defaults.
        #[cfg(target_arch = "wasm32")]
        let required_limits = if adapter_info.backend == wgpu::Backend::Gl {
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
        } else {
            wgpu::Limits::default()
        };
        #[cfg(not(target_arch = "wasm32"))]
        let required_limits = wgpu::Limits::default();

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("atlas-render"),
                required_features: if timing {
                    wgpu::Features::TIMESTAMP_QUERY
                } else {
                    wgpu::Features::empty()
                },
                required_limits,
                ..Default::default()
            })
            .await
            .map_err(RenderError::RequestDevice)?;

        let max_dimension = device.limits().max_texture_dimension_2d;
        if size.width > max_dimension || size.height > max_dimension {
            return Err(RenderError::TargetTooLarge {
                requested: size,
                max: max_dimension,
            });
        }

        // True when the target has no sRGB view and the shader must encode.
        let mut encode_srgb = false;
        let mut surface_format = None;
        let mut alpha_mode = None;
        let (target, color_format, present_mode) = match (source, surface) {
            (Some(source), Some(surface)) => {
                let caps = surface.get_capabilities(&adapter);
                let view_formats_ok = adapter
                    .get_downlevel_capabilities()
                    .flags
                    .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
                let choice = choose_surface_format(&caps.formats, view_formats_ok)
                    .ok_or(RenderError::UnsupportedSurface)?;
                let (format, view_format) = (choice.format, choice.view_format);
                encode_srgb = choice.shader_encodes_srgb;
                let present_mode = options.present_mode.choose(&caps.present_modes);
                let alpha = choose_alpha_mode(&caps.alpha_modes);
                surface_format = Some(format);
                alpha_mode = Some(alpha);
                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format,
                    color_space: wgpu::SurfaceColorSpace::Auto,
                    view_formats: if view_format == format {
                        Vec::new()
                    } else {
                        vec![view_format]
                    },
                    alpha_mode: alpha,
                    width: size.width.max(1),
                    height: size.height.max(1),
                    desired_maximum_frame_latency: 2,
                    present_mode,
                };
                if !size.is_empty() {
                    surface.configure(&device, &config);
                }
                (
                    Target::Window {
                        source,
                        surface: shared_surface(surface),
                        config,
                    },
                    view_format,
                    Some(present_mode),
                )
            }
            _ => {
                let (texture, view) = create_offscreen(&device, size);
                (Target::Offscreen { texture, view }, OFFSCREEN_FORMAT, None)
            }
        };

        let depth_view = create_depth(&device, size);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atlas-render shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Globals>() as u64),
                },
                count: None,
            }],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("per-draw layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("atlas-render pipeline layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&draw_layout)],
            immediate_size: 0,
        });

        let depth_stencil = wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let color_targets = [Some(wgpu::ColorTargetState {
            format: color_format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let mesh_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<MeshVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
        };
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<BuildingInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            // `flags` (offset 28) is not read by the shader yet.
            attributes: &wgpu::vertex_attr_array![
                2 => Float32x2,
                3 => Float32,
                4 => Float32,
                5 => Float32,
                6 => Uint32,
                7 => Uint32
            ],
        };

        let block_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<BlockInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                2 => Float32x2,
                3 => Float32x2,
                4 => Float32,
                5 => Float32,
                6 => Uint32,
                7 => Uint32
            ],
        };

        let boxes = |label: &str, entry: &str, instances: wgpu::VertexBufferLayout| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    buffers: &[Some(mesh_layout.clone()), Some(instances)],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(depth_stencil.clone()),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_building"),
                    compilation_options: Default::default(),
                    targets: &color_targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let building_pipeline = boxes("buildings", "vs_building", instance_layout);
        let block_pipeline = boxes("blocks", "vs_block", block_layout);

        let ground_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ground"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_ground"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_stencil),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_ground"),
                compilation_options: Default::default(),
                targets: &color_targets,
            }),
            multiview_mask: None,
            cache: None,
        });

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let draw_stride = (size_of::<DrawUniform>() as u64).next_multiple_of(align.max(1));
        let (draw_buffer, draw_bind_group) =
            create_draw_buffer(&device, &draw_layout, draw_stride, INITIAL_DRAW_SLOTS);

        let (mesh_v, mesh_i) = box_mesh();
        let mesh_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("box vertices"),
            contents: bytemuck::cast_slice(&mesh_v),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mesh_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("box indices"),
            contents: bytemuck::cast_slice(&mesh_i),
            usage: wgpu::BufferUsages::INDEX,
        });

        let gpu_timer = timing.then(|| GpuTimer {
            query_set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("map pass timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size: TIMESTAMP_BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp read-back"),
                size: TIMESTAMP_BYTES,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            period_ns: f64::from(queue.get_timestamp_period()),
            pending: false,
            ring: if cfg!(target_arch = "wasm32") {
                (0..GPU_TIME_SLOTS)
                    .map(|_| ReadSlot {
                        buffer: device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("timestamp read-back slot"),
                            size: TIMESTAMP_BYTES,
                            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                            mapped_at_creation: false,
                        }),
                        state: Arc::new(std::sync::Mutex::new(SlotState::Free)),
                    })
                    .collect()
            } else {
                Vec::new()
            },
        });

        Ok(Self {
            instance,
            adapter_info,
            device,
            queue,
            target,
            size,
            max_dimension,
            present_mode,
            surface_format,
            alpha_mode,
            color_format,
            depth_view,
            building_pipeline,
            block_pipeline,
            ground_pipeline,
            globals_buffer,
            globals_bind_group,
            draw_layout,
            draw_buffer,
            draw_bind_group,
            draw_stride,
            draw_slots: INITIAL_DRAW_SLOTS,
            draw_scratch: Vec::new(),
            mesh_vertices,
            mesh_indices,
            mesh_index_count: mesh_i.len() as u32,
            encode_srgb,
            buffers: Vec::new(),
            next_generation: 0,
            lens_blend: 0.0,
            gpu_timer,
            frames_drawn: 0,
        })
    }

    /// Blocking form of [`Renderer::new`] for native callers.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new_blocking(
        target: RenderTarget,
        size: PhysicalSize,
        options: RendererOptions,
    ) -> Result<Self, RenderError> {
        pollster::block_on(Self::new(target, size, options))
    }

    /// The adapter in use, for benchmark reports.
    #[must_use]
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    /// Whether the map pass is timed on the GPU: timing was asked for in
    /// [`RendererOptions::gpu_timing`] and the adapter offers timestamp
    /// queries.
    #[must_use]
    pub fn gpu_timing_supported(&self) -> bool {
        self.gpu_timer.is_some()
    }

    /// Waits until the GPU has finished all submitted work. When GPU timing
    /// is on and a frame was drawn since the last call, returns that frame's
    /// map pass GPU time in milliseconds.
    ///
    /// For benchmarks: call it after [`Renderer::render`] to include GPU time
    /// in a measured frame. Not for interactive use, where it would stall the
    /// pipeline. Native only: a browser cannot wait for the GPU; use
    /// [`Renderer::take_gpu_times`] there.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_frame(&mut self) -> Result<Option<f64>, RenderError> {
        let poll = |device: &wgpu::Device| {
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map(|_| ())
                .map_err(|e| RenderError::Poll(e.to_string()))
        };
        poll(&self.device)?;
        let Some(timer) = self.gpu_timer.as_mut().filter(|t| t.pending) else {
            return Ok(None);
        };
        timer.pending = false;
        let (tx, rx) = std::sync::mpsc::channel();
        timer
            .readback
            .map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = tx.send(result);
            });
        let read = (|| {
            poll(&self.device)?;
            rx.recv()
                .map_err(|e| RenderError::ReadBack(e.to_string()))?
                .map_err(|e| RenderError::ReadBack(e.to_string()))?;
            let mapped = timer
                .readback
                .get_mapped_range(..)
                .map_err(|e| RenderError::ReadBack(e.to_string()))?;
            let stamp = |i: usize| {
                let mut b = [0u8; 8];
                b.copy_from_slice(&mapped[i * 8..i * 8 + 8]);
                u64::from_le_bytes(b)
            };
            Ok(stamp(1).saturating_sub(stamp(0)))
        })();
        match read {
            Ok(ticks) => {
                timer.readback.unmap();
                Ok(Some(gpu_ms(ticks, timer.period_ns)))
            }
            Err(e) => {
                // The read-back buffer may still be mapped or pending a map;
                // stop timing so no later frame copies into it.
                self.gpu_timer = None;
                Err(e)
            }
        }
    }

    /// Frames drawn so far by [`Renderer::render`]; skipped frames are not
    /// counted. The frame just drawn has number `frames_drawn() - 1`, which
    /// is the number [`Renderer::take_gpu_times`] reports for it.
    #[must_use]
    pub fn frames_drawn(&self) -> u64 {
        self.frames_drawn
    }

    /// WebAssembly GPU timing: the map pass GPU times read back since the
    /// last call, as `(frame number, milliseconds)`, without waiting. A frame
    /// drawn while every read-back slot was busy is not timed. Always empty
    /// on native targets (use [`Renderer::finish_frame`]) and when GPU timing
    /// is off.
    pub fn take_gpu_times(&mut self) -> Vec<(u64, f64)> {
        let mut out = Vec::new();
        let Some(timer) = self.gpu_timer.as_mut() else {
            return out;
        };
        if timer.ring.is_empty() {
            return out;
        }
        // Lets callbacks run on native; a no-op in the browser, where the
        // event loop delivers them.
        let _ = self.device.poll(wgpu::PollType::Poll);
        for slot in &timer.ring {
            let state = *slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if let SlotState::Mapped(frame) = state {
                let ticks = slot.buffer.get_mapped_range(..).ok().map(|mapped| {
                    let stamp = |i: usize| {
                        let mut b = [0u8; 8];
                        b.copy_from_slice(&mapped[i * 8..i * 8 + 8]);
                        u64::from_le_bytes(b)
                    };
                    stamp(1).saturating_sub(stamp(0))
                });
                slot.buffer.unmap();
                *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::Free;
                if let Some(ticks) = ticks {
                    out.push((frame, gpu_ms(ticks, timer.period_ns)));
                }
            }
        }
        out.sort_by_key(|(frame, _)| *frame);
        out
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

    /// Lens blend factor: 0.0 draws set `a` of every instance, 1.0 set `b`.
    pub fn set_lens_blend(&mut self, blend: f32) {
        self.lens_blend = blend.clamp(0.0, 1.0);
    }

    #[must_use]
    pub fn lens_blend(&self) -> f32 {
        self.lens_blend
    }

    /// Resizes the target, in physical pixels. A zero size pauses drawing.
    ///
    /// A size above the adapter's texture limit does not panic: the current
    /// target is kept and [`Renderer::render`] returns
    /// [`FrameSkip::Oversize`] until a valid size is given.
    ///
    /// Call this on every window resize before the next [`Renderer::render`]:
    /// the renderer cannot ask the window for its size, so a reconfigure uses
    /// the last size given here.
    pub fn resize(&mut self, size: PhysicalSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        if size.width > self.max_dimension || size.height > self.max_dimension {
            return;
        }
        self.depth_view = create_depth(&self.device, size);
        match &mut self.target {
            Target::Window {
                surface, config, ..
            } => {
                if !size.is_empty() {
                    config.width = size.width;
                    config.height = size.height;
                    surface.configure(&self.device, config);
                }
            }
            Target::Offscreen { texture, view } => {
                (*texture, *view) = create_offscreen(&self.device, size);
            }
        }
    }

    /// Uploads building instances into a new GPU buffer.
    pub fn upload_instances(&mut self, instances: &[BuildingInstance]) -> BufferId {
        let contents: &[u8] = if instances.is_empty() {
            // wgpu rejects zero-sized vertex buffers; keep one empty record.
            bytemuck::bytes_of(&ZERO_INSTANCE)
        } else {
            bytemuck::cast_slice(instances)
        };
        self.upload(contents, instances.len(), BufferKind::Buildings)
    }

    /// Uploads blocks (merged blocks or plates, by `role`) into a new GPU
    /// buffer. Batches naming it draw rectangles with no inset.
    pub fn upload_blocks(&mut self, blocks: &[BlockInstance], role: BlockRole) -> BufferId {
        let contents: &[u8] = if blocks.is_empty() {
            bytemuck::bytes_of(&ZERO_INSTANCE)
        } else {
            bytemuck::cast_slice(blocks)
        };
        self.upload(contents, blocks.len(), BufferKind::Blocks(role))
    }

    fn upload(&mut self, contents: &[u8], len: usize, kind: BufferKind) -> BufferId {
        let buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("building instances"),
                contents,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        let entry = InstanceBuffer {
            buffer,
            len: len as u32,
            generation,
            kind,
        };
        let slot = if let Some(slot) = self.buffers.iter().position(Option::is_none) {
            self.buffers[slot] = Some(entry);
            slot
        } else {
            self.buffers.push(Some(entry));
            self.buffers.len() - 1
        };
        BufferId {
            slot: slot as u32,
            generation,
        }
    }

    /// Overwrites instances starting at index `first` of an uploaded building
    /// buffer, for example to write a new lens set. Returns `false` (and
    /// writes nothing) if the buffer is unknown, holds blocks, or the range
    /// does not fit.
    pub fn write_instances(
        &mut self,
        id: BufferId,
        first: u32,
        instances: &[BuildingInstance],
    ) -> bool {
        let Some(entry) = self.buffer(id) else {
            return false;
        };
        if entry.kind != BufferKind::Buildings {
            return false;
        }
        let end = u64::from(first) + instances.len() as u64;
        if end > u64::from(entry.len) {
            return false;
        }
        if !instances.is_empty() {
            let offset = u64::from(first) * size_of::<BuildingInstance>() as u64;
            self.queue
                .write_buffer(&entry.buffer, offset, bytemuck::cast_slice(instances));
        }
        true
    }

    fn buffer(&self, id: BufferId) -> Option<&InstanceBuffer> {
        lookup(&self.buffers, id)
    }

    /// Frees an uploaded buffer. Its id stays invalid: batches still naming it
    /// are skipped, even after the slot is reused.
    pub fn remove_instances(&mut self, id: BufferId) {
        if self.buffer(id).is_some() {
            self.buffers[id.slot as usize] = None;
        }
    }

    /// Draws one frame: the ground, then each batch as one instanced draw,
    /// in order. Put plate batches first so blocks and buildings draw over
    /// them.
    ///
    /// Batches with an unknown buffer, an empty range, or a range past the
    /// end of their buffer are skipped and not counted.
    pub fn render(&mut self, camera: &MapCamera, batches: &[BuildingBatch]) -> FrameStats {
        let acquire_clock = Stopwatch::start();
        let acquired = match self.acquire() {
            Ok(a) => a,
            Err(skip) => {
                // A timed-out or occluded acquire can be the long wait (#50).
                let mut stats = FrameStats::skipped(skip);
                stats.acquire_ms = acquire_clock.ms();
                return stats;
            }
        };
        let acquire_ms = acquire_clock.ms();
        let mut stats = self.draw_into(&acquired.view, camera, batches);
        stats.acquire_ms = acquire_ms;

        let present_clock = Stopwatch::start();
        self.finish(acquired);
        stats.present_ms = present_clock.ms();
        stats
    }

    /// Encodes and submits one frame into `view`. Neither acquires nor
    /// presents.
    fn draw_into(
        &mut self,
        view: &wgpu::TextureView,
        camera: &MapCamera,
        batches: &[BuildingBatch],
    ) -> FrameStats {
        let clock = Stopwatch::start();
        let (view_proj, eye) = camera.view_proj_relative();
        self.write_globals(view_proj, camera.distance);

        // Per-draw offsets: slot 0 is the ground, then one per drawn batch.
        let drawn: Vec<(&BuildingBatch, &InstanceBuffer)> = batches
            .iter()
            .filter_map(|b| {
                let entry = lookup(&self.buffers, b.buffer)?;
                (b.instances.start < b.instances.end && b.instances.end <= entry.len)
                    .then_some((b, entry))
            })
            .collect();
        let slots = drawn.len() as u64 + 1;
        if slots > self.draw_slots {
            let new_slots = slots.next_power_of_two();
            (self.draw_buffer, self.draw_bind_group) =
                create_draw_buffer(&self.device, &self.draw_layout, self.draw_stride, new_slots);
            self.draw_slots = new_slots;
        }
        let stride = self.draw_stride as usize;
        self.draw_scratch.clear();
        self.draw_scratch.resize(slots as usize * stride, 0);
        let ground_rel = camera_relative(camera.target.extend(0.0), eye);
        write_slot(&mut self.draw_scratch, 0, stride, ground_rel.to_array());
        for (i, (batch, _)) in drawn.iter().enumerate() {
            let rel = camera_relative(batch.origin, eye);
            write_slot(&mut self.draw_scratch, i + 1, stride, rel.to_array());
        }
        self.queue
            .write_buffer(&self.draw_buffer, 0, &self.draw_scratch);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let [gr, gg, gb] = if self.encode_srgb {
            crate::NIGHT_GROUND_SRGB.map(|c| f64::from(c) / 255.0)
        } else {
            ground_linear()
        };
        let mut stats = FrameStats::default();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: gr,
                            g: gg,
                            b: gb,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.gpu_timer.as_ref().map(|t| {
                    wgpu::RenderPassTimestampWrites {
                        query_set: &t.query_set,
                        beginning_of_pass_write_index: Some(0),
                        end_of_pass_write_index: Some(1),
                    }
                }),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.globals_bind_group, &[]);

            pass.set_pipeline(&self.ground_pipeline);
            pass.set_bind_group(1, &self.draw_bind_group, &[0]);
            pass.draw(0..4, 0..1);
            stats.draw_calls += 1;

            if !drawn.is_empty() {
                pass.set_vertex_buffer(0, self.mesh_vertices.slice(..));
                pass.set_index_buffer(self.mesh_indices.slice(..), wgpu::IndexFormat::Uint16);
                let mut bound: Option<BufferId> = None;
                let mut blocks_bound: Option<bool> = None;
                for (i, (batch, entry)) in drawn.iter().enumerate() {
                    let is_block = entry.kind != BufferKind::Buildings;
                    if blocks_bound != Some(is_block) {
                        pass.set_pipeline(if is_block {
                            &self.block_pipeline
                        } else {
                            &self.building_pipeline
                        });
                        blocks_bound = Some(is_block);
                    }
                    if bound != Some(batch.buffer) {
                        pass.set_vertex_buffer(1, entry.buffer.slice(..));
                        bound = Some(batch.buffer);
                    }
                    let offset = ((i + 1) * stride) as u32;
                    pass.set_bind_group(1, &self.draw_bind_group, &[offset]);
                    pass.draw_indexed(0..self.mesh_index_count, 0, batch.instances.clone());
                    stats.draw_calls += 1;
                    let count = batch.instances.end - batch.instances.start;
                    match entry.kind {
                        BufferKind::Blocks(BlockRole::Plate) => stats.plate_instances += count,
                        _ => stats.instances += count,
                    }
                }
            }
        }
        let frame = self.frames_drawn;
        self.frames_drawn += 1;
        // The non-blocking slot this frame's timestamps go to, if any.
        let mut ring_slot = None;
        if let Some(t) = self.gpu_timer.as_mut() {
            encoder.resolve_query_set(&t.query_set, 0..2, &t.resolve, 0);
            if t.ring.is_empty() {
                encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.readback, 0, TIMESTAMP_BYTES);
                t.pending = true;
            } else if let Some(i) = t
                .ring
                .iter()
                .position(|s| *s.state.lock().unwrap_or_else(|e| e.into_inner()) == SlotState::Free)
            {
                encoder.copy_buffer_to_buffer(&t.resolve, 0, &t.ring[i].buffer, 0, TIMESTAMP_BYTES);
                ring_slot = Some(i);
            }
        }
        self.queue.submit([encoder.finish()]);
        if let (Some(i), Some(t)) = (ring_slot, self.gpu_timer.as_ref()) {
            let slot = &t.ring[i];
            *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::Pending(frame);
            let state = slot.state.clone();
            slot.buffer
                .map_async(wgpu::MapMode::Read, .., move |result| {
                    *state.lock().unwrap_or_else(|e| e.into_inner()) = match result {
                        Ok(()) => SlotState::Mapped(frame),
                        Err(_) => SlotState::Failed,
                    };
                });
        }
        stats.cpu_encode_ms = clock.ms();
        stats
    }

    /// Gets the texture to draw into: the next surface texture (with whether
    /// the surface must be reconfigured after presenting it), or the
    /// offscreen target. `Err` names why this frame is skipped.
    fn acquire(&mut self) -> Result<Acquired, FrameSkip> {
        self.check_size()?;
        let surface = match &self.target {
            Target::Window { surface, .. } => surface.clone(),
            Target::Offscreen { view, .. } => {
                return Ok(Acquired {
                    surface_texture: None,
                    view: view.clone(),
                    reconfigure_after_present: false,
                });
            }
        };
        let current = surface.get_current_texture();
        self.accept(current)
    }

    /// A target size that cannot be drawn is a skipped frame.
    fn check_size(&self) -> Result<(), FrameSkip> {
        if self.size.is_empty() {
            return Err(FrameSkip::ZeroSize);
        }
        if self.size.width > self.max_dimension || self.size.height > self.max_dimension {
            return Err(FrameSkip::Oversize);
        }
        Ok(())
    }

    /// Applies the surface policy to an acquired surface texture: a texture
    /// to draw into (and whether to reconfigure after presenting it), or why
    /// the frame is skipped, after reconfiguring or recreating the surface
    /// when that is the policy. Main thread only (#50: a [`SurfaceLink`] only
    /// acquires and presents).
    fn accept(&mut self, current: wgpu::CurrentSurfaceTexture) -> Result<Acquired, FrameSkip> {
        let Target::Window {
            source,
            surface,
            config,
        } = &mut self.target
        else {
            return Err(FrameSkip::Validation);
        };
        let mut reconfigure_after_present = false;
        let status = SurfaceStatus::from_wgpu(&current);
        match surface_action(status) {
            SurfaceAction::Render => {}
            SurfaceAction::RenderThenReconfigure => reconfigure_after_present = true,
            SurfaceAction::Reconfigure => {
                drop(current);
                surface.configure(&self.device, config);
                return Err(FrameSkip::Reconfigured);
            }
            SurfaceAction::Recreate => {
                drop(current);
                match self.instance.create_surface(source.target()) {
                    Ok(new_surface) => {
                        *surface = shared_surface(new_surface);
                        surface.configure(&self.device, config);
                        return Err(FrameSkip::Recreated);
                    }
                    Err(e) => {
                        log_error(&format!("surface lost and not recreated: {e}"));
                        return Err(FrameSkip::SurfaceLost);
                    }
                }
            }
            SurfaceAction::Skip => {
                return Err(match status {
                    SurfaceStatus::Occluded => FrameSkip::Occluded,
                    SurfaceStatus::Timeout => FrameSkip::Timeout,
                    _ => FrameSkip::Validation,
                });
            }
        }
        let texture = match current {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => return Err(FrameSkip::Validation),
        };
        let view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.color_format),
            ..Default::default()
        });
        Ok(Acquired {
            surface_texture: Some(texture),
            view,
            reconfigure_after_present,
        })
    }

    /// A handle that acquires and presents this renderer's window surface
    /// from another thread (#50), so the thread that owns the renderer never
    /// waits for the display. `None` for an offscreen renderer. Get a fresh
    /// one for each acquire: recreating a lost surface replaces it.
    ///
    /// The owner must not call [`Renderer::resize`] or
    /// [`Renderer::reconfigure`] while a texture acquired through a link is
    /// outstanding (acquired and not yet presented or dropped).
    #[must_use]
    pub fn surface_link(&self) -> Option<SurfaceLink> {
        match &self.target {
            Target::Window { surface, .. } => Some(SurfaceLink {
                surface: surface.clone(),
                queue: self.queue.clone(),
            }),
            Target::Offscreen { .. } => None,
        }
    }

    /// Draws one frame like [`Renderer::render`] into a texture a
    /// [`SurfaceLink`] acquired, and hands it back for that link to present.
    /// Reconfiguring or recreating the surface, when the acquire result asks
    /// for it, happens here on the owning thread. `None` when nothing is to
    /// be presented (the frame was skipped; see [`FrameStats::skipped`]).
    pub fn render_acquired(
        &mut self,
        acquired: AcquiredSurface,
        camera: &MapCamera,
        batches: &[BuildingBatch],
    ) -> (FrameStats, Option<PresentFrame>) {
        if let Err(skip) = self.check_size() {
            return (FrameStats::skipped(skip), None);
        }
        let acquired = match self.accept(acquired.0) {
            Ok(a) => a,
            Err(skip) => return (FrameStats::skipped(skip), None),
        };
        let stats = self.draw_into(&acquired.view, camera, batches);
        let frame = acquired.surface_texture.map(|texture| PresentFrame {
            texture,
            reconfigure_after: acquired.reconfigure_after_present,
        });
        (stats, frame)
    }

    /// Configures the window surface again for the current size (after a
    /// [`PresentFrame::reconfigure_after`] frame was presented). No texture
    /// acquired through a [`SurfaceLink`] may be outstanding.
    pub fn reconfigure(&mut self) {
        if self.size.is_empty() {
            return;
        }
        if let Target::Window {
            surface, config, ..
        } = &self.target
        {
            surface.configure(&self.device, config);
        }
    }

    /// Presents an acquired surface texture and reconfigures the surface if
    /// acquiring asked for it.
    fn finish(&mut self, acquired: Acquired) {
        if let Some(texture) = acquired.surface_texture {
            self.queue.present(texture);
        }
        if acquired.reconfigure_after_present
            && let Target::Window {
                surface, config, ..
            } = &self.target
        {
            surface.configure(&self.device, config);
        }
    }

    /// Fills the whole target with one sRGB colour and presents it: no
    /// ground, no buildings. The desktop shell's compositing self-test uses
    /// it to show a colour it can recognise in a capture of the window.
    pub fn render_solid(&mut self, srgb: [u8; 3]) -> FrameStats {
        let acquire_clock = Stopwatch::start();
        let acquired = match self.acquire() {
            Ok(a) => a,
            Err(skip) => {
                // A timed-out or occluded acquire can be the long wait (#50).
                let mut stats = FrameStats::skipped(skip);
                stats.acquire_ms = acquire_clock.ms();
                return stats;
            }
        };
        let acquire_ms = acquire_clock.ms();
        let clock = Stopwatch::start();
        let [r, g, b] = if self.encode_srgb {
            srgb.map(|c| f64::from(c) / 255.0)
        } else {
            srgb.map(srgb_to_linear)
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("solid"),
            });
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("solid"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &acquired.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
        self.queue.submit([encoder.finish()]);
        let mut stats = FrameStats {
            cpu_encode_ms: clock.ms(),
            acquire_ms,
            ..FrameStats::default()
        };
        let present_clock = Stopwatch::start();
        self.finish(acquired);
        stats.present_ms = present_clock.ms();
        stats
    }

    fn write_globals(&self, view_proj: Mat4, distance: f64) {
        let [gr, gg, gb] = ground_linear();
        let light = glam::Vec3::new(0.35, 0.55, 0.76).normalize();
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            light_dir: [light.x, light.y, light.z, 0.0],
            params: [
                self.lens_blend,
                PLOT_INSET,
                (distance * 1000.0).max(10_000.0) as f32,
                if self.encode_srgb { 1.0 } else { 0.0 },
            ],
            ground: [gr as f32, gg as f32, gb as f32, 1.0],
        };
        self.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
    }

    /// Reads the offscreen target back as tightly packed RGBA8 sRGB rows, top
    /// row first. Waits for the GPU, so native only. For tests and captures.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_pixels(&self) -> Result<Vec<u8>, RenderError> {
        let Target::Offscreen { texture, .. } = &self.target else {
            return Err(RenderError::NotOffscreen);
        };
        let PhysicalSize { width, height } = self.size;
        if width > self.max_dimension || height > self.max_dimension {
            // The texture still has its last valid size (see `resize`).
            return Err(RenderError::TargetTooLarge {
                requested: self.size,
                max: self.max_dimension,
            });
        }
        if width == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let row = width * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read-back"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("read-back"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::ReadBack(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::ReadBack(e.to_string()))?
            .map_err(|e| RenderError::ReadBack(e.to_string()))?;

        let mut out = Vec::with_capacity((row * height) as usize);
        {
            let mapped = buffer
                .get_mapped_range(..)
                .map_err(|e| RenderError::ReadBack(e.to_string()))?;
            for y in 0..height as usize {
                let start = y * padded as usize;
                out.extend_from_slice(&mapped[start..start + row as usize]);
            }
        }
        buffer.unmap();
        Ok(out)
    }
}

/// Timestamp ticks to milliseconds.
fn gpu_ms(ticks: u64, period_ns: f64) -> f64 {
    ticks as f64 * period_ns / 1e6
}

const ZERO_INSTANCE: BuildingInstance = BuildingInstance {
    local_xy: [0.0; 2],
    footprint: 0.0,
    height_a: 0.0,
    height_b: 0.0,
    color_a: 0,
    color_b: 0,
    flags: 0,
};

fn lookup(buffers: &[Option<InstanceBuffer>], id: BufferId) -> Option<&InstanceBuffer> {
    buffers
        .get(id.slot as usize)?
        .as_ref()
        .filter(|e| e.generation == id.generation)
}

fn write_slot(scratch: &mut [u8], slot: usize, stride: usize, offset: [f32; 3]) {
    let uniform = DrawUniform {
        offset: [offset[0], offset[1], offset[2], 0.0],
    };
    let start = slot * stride;
    scratch[start..start + size_of::<DrawUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
}

fn create_draw_buffer(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    stride: u64,
    slots: u64,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("per-draw uniforms"),
        size: stride * slots,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("per-draw uniforms"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
            }),
        }],
    });
    (buffer, bind_group)
}

fn create_depth(device: &wgpu::Device, size: PhysicalSize) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width: size.width.max(1),
                height: size.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn create_offscreen(
    device: &wgpu::Device,
    size: PhysicalSize,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen colour"),
        size: wgpu::Extent3d {
            width: size.width.max(1),
            height: size.height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn log_error(message: &str) {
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
    fn alpha_mode_is_opaque_when_offered() {
        use wgpu::CompositeAlphaMode as A;
        assert_eq!(
            choose_alpha_mode(&[A::PostMultiplied, A::Opaque]),
            A::Opaque
        );
        assert_eq!(choose_alpha_mode(&[A::Inherit]), A::Auto);
        assert_eq!(choose_alpha_mode(&[]), A::Auto);
    }

    #[test]
    fn box_mesh_has_five_faces_and_no_bottom() {
        let (v, i) = box_mesh();
        assert_eq!(v.len(), 20);
        assert_eq!(i.len(), 30);
        assert!(v.iter().all(|v| v.normal != [0.0, 0.0, -1.0]));
    }

    #[test]
    fn box_mesh_winding_faces_outward() {
        let (v, i) = box_mesh();
        for tri in i.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| glam::Vec3::from(v[tri[k] as usize].position));
            let n = (b - a).cross(c - a).normalize();
            let expected = glam::Vec3::from(v[tri[0] as usize].normal);
            assert!((n - expected).length() < 1e-6, "{n} vs {expected}");
        }
    }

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

    #[test]
    fn surface_format_choice() {
        use wgpu::TextureFormat as F;
        let pick = |f: &[F], ok| choose_surface_format(f, ok).unwrap();
        let c = pick(&[F::Bgra8Unorm, F::Bgra8UnormSrgb], false);
        assert_eq!(
            (c.format, c.view_format, c.shader_encodes_srgb),
            (F::Bgra8UnormSrgb, F::Bgra8UnormSrgb, false)
        );
        let c = pick(&[F::Rgba8Unorm], true);
        assert_eq!(
            (c.format, c.view_format, c.shader_encodes_srgb),
            (F::Rgba8Unorm, F::Rgba8UnormSrgb, false)
        );
        let c = pick(&[F::Rgba8Unorm], false);
        assert_eq!(
            (c.format, c.view_format, c.shader_encodes_srgb),
            (F::Rgba8Unorm, F::Rgba8Unorm, true)
        );
        let c = pick(&[F::Rgb10a2Unorm], true);
        assert_eq!(
            (c.view_format, c.shader_encodes_srgb),
            (F::Rgb10a2Unorm, true)
        );
        let c = pick(&[F::Rgba16Float], true);
        assert_eq!(
            (c.view_format, c.shader_encodes_srgb),
            (F::Rgba16Float, false)
        );
        assert!(choose_surface_format(&[], true).is_none());
    }

    #[test]
    fn timestamp_ticks_to_ms() {
        assert_eq!(gpu_ms(0, 1.0), 0.0);
        assert_eq!(gpu_ms(2_500_000, 1.0), 2.5);
        assert!((gpu_ms(1_000, 41.666) - 0.041_666).abs() < 1e-12);
    }

    #[test]
    fn uniform_layouts_match_shader() {
        assert_eq!(size_of::<Globals>(), 112);
        assert_eq!(size_of::<DrawUniform>(), 16);
    }
}
