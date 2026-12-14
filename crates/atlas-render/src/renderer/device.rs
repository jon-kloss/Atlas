//! Opening the renderer: instance, surface, adapter, device and limits, then
//! the target and the passes.

use super::passes::bloom::BloomPass;
use super::passes::post::PostPass;
use super::passes::scene::ScenePass;
use super::quality::{HDR_FORMAT, RenderCaps, usable_features};
use super::target::{
    DEPTH_FORMAT, OFFSCREEN_FORMAT, OFFSCREEN_UNORM_FORMAT, SceneTargets, SurfaceSource, Target,
    choose_alpha_mode, choose_surface_format, create_offscreen, shared_surface,
};
use super::timing::GpuTimer;
use super::{PhysicalSize, RenderError, RenderTarget, Renderer, RendererOptions};
use crate::governor::{Governor, QualityLevel};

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
            RenderTarget::Offscreen | RenderTarget::OffscreenNoSrgbView => None,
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
        // The bloom chain takes half the memory in `Rg11b10Ufloat` where
        // the adapter can render to it (#114).
        let mut required_features = adapter.features() & wgpu::Features::RG11B10UFLOAT_RENDERABLE;
        if timing {
            required_features |= wgpu::Features::TIMESTAMP_QUERY;
        }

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
                required_features,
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
                let format = if matches!(target, RenderTarget::OffscreenNoSrgbView) {
                    encode_srgb = true;
                    OFFSCREEN_UNORM_FORMAT
                } else {
                    OFFSCREEN_FORMAT
                };
                let (texture, view) = create_offscreen(&device, size, format);
                (
                    Target::Offscreen {
                        texture,
                        view,
                        format,
                    },
                    format,
                    None,
                )
            }
        };

        // Probe once what HDR and MSAA the device allows (#113).
        let features = device.features();
        let caps = RenderCaps::from_features(
            usable_features(&adapter, features, HDR_FORMAT),
            usable_features(&adapter, features, color_format),
            usable_features(&adapter, features, DEPTH_FORMAT),
            encode_srgb,
        );
        let (ceiling, floor) = QualityLevel::range(|l| l.limit(options.quality).clamp(caps));
        let governor = Governor::new(ceiling, floor);
        let quality = governor.level().limit(options.quality).clamp(caps);
        let scene_targets = SceneTargets::new(&device, size, quality, color_format);
        let mut bloom = BloomPass::new(&device);
        bloom.rebuild(
            &device,
            &queue,
            scene_targets.hdr.as_ref(),
            size,
            quality.bloom,
        );
        let scene_format = if quality.hdr {
            HDR_FORMAT
        } else {
            color_format
        };
        let scene = ScenePass::new(&device, scene_format, quality.samples());
        let post = scene_targets
            .hdr
            .as_ref()
            .map(|hdr| PostPass::new(&device, color_format, hdr, bloom.output(), bloom.format()));
        let gpu_timer = timing.then(|| GpuTimer::new(&device, &queue));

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
            caps,
            requested: options.quality,
            quality,
            governor,
            on_quality: None,
            scene_targets,
            scene,
            post,
            bloom,
            text: None,
            placed_text: crate::text::PlacedText::default(),
            text_scale: 1.0,
            encode_srgb,
            buffers: Vec::new(),
            next_generation: 0,
            lens_blend: 0.0,
            floors_factor: 0.0,
            flat: 0.0,
            theme: crate::Theme::night(),
            gpu_timer,
            pick: None,
            highlight: [0, 0],
            frames_drawn: 0,
            ribbons: None,
            ribbon_pulses: false,
            ribbon_motion: true,
            clock_ms: 0.0,
            ribbons_offered: 0,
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
}
