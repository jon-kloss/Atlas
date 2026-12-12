//! Where frames go: the window surface or the offscreen texture, the scene
//! targets in front of it (depth, multisampled colour and the HDR texture,
//! #113), resizing, acquiring and presenting, the [`SurfaceLink`] that does
//! both from another thread (#50), and reading the offscreen target back.

use std::fmt;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use super::RenderError;
use super::{PhysicalSize, RenderWindow, Renderer, log_error};
use crate::renderer::frame::FrameSkip;
use crate::renderer::passes::post::PostPass;
use crate::renderer::quality::{HDR_FORMAT, RenderQuality};
use crate::surface_state::{SurfaceAction, SurfaceStatus, surface_action};

/// Where frames go.
#[derive(Clone)]
pub enum RenderTarget {
    /// A window. The renderer keeps the handle so it can create the surface
    /// again if it is lost.
    Window(Arc<dyn RenderWindow>),
    /// A texture of the requested size, read back with
    /// [`Renderer::read_pixels`].
    Offscreen,
    /// Like [`RenderTarget::Offscreen`], but a texture with no sRGB view, so
    /// the shader encodes sRGB itself, as it does on window surfaces that
    /// offer none. For tests of that path.
    OffscreenNoSrgbView,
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
            Self::OffscreenNoSrgbView => f.write_str("OffscreenNoSrgbView"),
            #[cfg(target_arch = "wasm32")]
            Self::Canvas(_) => f.write_str("Canvas"),
        }
    }
}

/// What a window surface is created from, kept so a lost surface can be
/// created again.
#[derive(Clone)]
pub(super) enum SurfaceSource {
    Window(Arc<dyn RenderWindow>),
    #[cfg(target_arch = "wasm32")]
    Canvas(web_sys::HtmlCanvasElement),
}

impl SurfaceSource {
    pub(super) fn target(&self) -> wgpu::SurfaceTarget<'static> {
        match self {
            Self::Window(w) => wgpu::SurfaceTarget::Window(Box::new(w.clone())),
            #[cfg(target_arch = "wasm32")]
            Self::Canvas(c) => wgpu::SurfaceTarget::Canvas(c.clone()),
        }
    }
}

pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub(super) const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The offscreen format of [`RenderTarget::OffscreenNoSrgbView`].
pub(super) const OFFSCREEN_UNORM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The surface format, the view format pipelines render into, and whether the
/// shader must encode sRGB itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FormatChoice {
    pub(super) format: wgpu::TextureFormat,
    pub(super) view_format: wgpu::TextureFormat,
    pub(super) shader_encodes_srgb: bool,
}

/// Prefers an sRGB surface format. Otherwise uses the first format with an
/// sRGB view when the adapter allows surface view formats (GL does not).
/// Otherwise renders into the plain format and encodes sRGB in the shader,
/// except for float formats, which take linear values.
pub(super) fn choose_surface_format(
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
pub(super) fn choose_alpha_mode(
    available: &[wgpu::CompositeAlphaMode],
) -> wgpu::CompositeAlphaMode {
    if available.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        wgpu::CompositeAlphaMode::Auto
    }
}

/// The surface, shareable with a [`SurfaceLink`]. On WebAssembly nothing
/// crosses threads (wgpu's surface is not `Send` there), so the `Arc` is only
/// shared ownership.
#[cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]
pub(super) fn shared_surface(surface: wgpu::Surface<'static>) -> Arc<wgpu::Surface<'static>> {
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
pub struct AcquiredSurface(pub(super) wgpu::CurrentSurfaceTexture);

impl AcquiredSurface {
    /// The outcome, without the texture.
    #[must_use]
    pub fn status(&self) -> SurfaceStatus {
        SurfaceStatus::from_wgpu(&self.0)
    }
}

/// A drawn frame waiting to be presented by [`SurfaceLink::present`].
pub struct PresentFrame {
    pub(super) texture: wgpu::SurfaceTexture,
    pub(super) reconfigure_after: bool,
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
pub(super) struct Acquired {
    pub(super) surface_texture: Option<wgpu::SurfaceTexture>,
    pub(super) view: wgpu::TextureView,
    pub(super) reconfigure_after_present: bool,
}

pub(super) enum Target {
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
        format: wgpu::TextureFormat,
    },
}

impl Renderer {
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
        // The first frames at a new size are not a measure of the GPU.
        self.governor.restart();
        self.recreate_scene_targets();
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
            Target::Offscreen {
                texture,
                view,
                format,
            } => {
                (*texture, *view) = create_offscreen(&self.device, size, *format);
            }
        }
    }

    /// Creates the depth, multisampled colour and HDR textures and the
    /// bloom chain again for the current size and quality, all together,
    /// and points the tone-map pass at the new HDR texture and bloom (created with the first HDR target, dropped
    /// when HDR goes off). Called on resize and on a quality change; like
    /// `resize`, never while a texture acquired through a [`SurfaceLink`]
    /// is outstanding.
    pub(super) fn recreate_scene_targets(&mut self) {
        let size = if self.size.width > self.max_dimension || self.size.height > self.max_dimension
        {
            self.scene_targets.size
        } else {
            self.size
        };
        self.scene_targets = SceneTargets::new(&self.device, size, self.quality, self.color_format);
        self.bloom.rebuild(
            &self.device,
            &self.queue,
            self.scene_targets.hdr.as_ref(),
            size,
            self.quality.bloom,
        );
        match (&self.scene_targets.hdr, &mut self.post) {
            (Some(hdr), Some(post)) => post.set_input(&self.device, hdr, self.bloom.output()),
            (Some(hdr), None) => {
                self.post = Some(PostPass::new(
                    &self.device,
                    self.color_format,
                    hdr,
                    self.bloom.output(),
                    self.bloom.format(),
                ));
            }
            (None, _) => self.post = None,
        }
    }

    /// Gets the texture to draw into: the next surface texture (with whether
    /// the surface must be reconfigured after presenting it), or the
    /// offscreen target. `Err` names why this frame is skipped.
    pub(super) fn acquire(&mut self) -> Result<Acquired, FrameSkip> {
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
    pub(super) fn check_size(&self) -> Result<(), FrameSkip> {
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
    pub(super) fn accept(
        &mut self,
        current: wgpu::CurrentSurfaceTexture,
    ) -> Result<Acquired, FrameSkip> {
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
    pub(super) fn finish(&mut self, acquired: Acquired) {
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

/// The textures the scene pass draws into before the output (#113).
pub(super) struct SceneTargets {
    /// The size they were made for (kept when a resize is over the limit).
    pub(super) size: PhysicalSize,
    /// Depth, with the scene's sample count.
    pub(super) depth: wgpu::TextureView,
    /// Multisampled colour, resolved at the end of the scene pass. With
    /// MSAA only.
    pub(super) msaa: Option<wgpu::TextureView>,
    /// The single-sample HDR texture the scene ends in and the tone map
    /// reads. With HDR only.
    pub(super) hdr: Option<wgpu::TextureView>,
}

impl SceneTargets {
    pub(super) fn new(
        device: &wgpu::Device,
        size: PhysicalSize,
        quality: RenderQuality,
        output_format: wgpu::TextureFormat,
    ) -> Self {
        let samples = quality.samples();
        let scene_format = if quality.hdr {
            HDR_FORMAT
        } else {
            output_format
        };
        let texture = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size.width.max(1),
                        height: size.height.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        Self {
            size,
            depth: texture("depth", DEPTH_FORMAT, samples, attach),
            msaa: (samples > 1)
                .then(|| texture("scene colour (msaa)", scene_format, samples, attach)),
            hdr: quality.hdr.then(|| {
                texture(
                    "scene colour (hdr)",
                    HDR_FORMAT,
                    1,
                    attach | wgpu::TextureUsages::TEXTURE_BINDING,
                )
            }),
        }
    }

    /// The colour attachment of the scene pass and its resolve target,
    /// given the output view: MSAA resolves into the HDR texture, or into
    /// the output without HDR; without MSAA the scene draws straight into
    /// the HDR texture or the output.
    pub(super) fn colour<'a>(
        &'a self,
        output: &'a wgpu::TextureView,
    ) -> (&'a wgpu::TextureView, Option<&'a wgpu::TextureView>) {
        let single = self.hdr.as_ref().unwrap_or(output);
        match &self.msaa {
            Some(msaa) => (msaa, Some(single)),
            None => (single, None),
        }
    }
}

pub(super) fn create_offscreen(
    device: &wgpu::Device,
    size: PhysicalSize,
    format: wgpu::TextureFormat,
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
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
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
}
