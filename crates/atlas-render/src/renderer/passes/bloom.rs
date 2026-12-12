//! The bloom passes (#114): from the resolved HDR scene texture, a chain of
//! smaller textures down (the first thresholds colour times emission) and
//! back up, each one full-screen triangle into its own texture. The tone
//! map adds the top of the up chain to the scene (`post.rs`).
//!
//! [`Bloom::Full`] starts at half the target size with 5 levels (9 draws);
//! [`Bloom::Half`] at a quarter with 3 (5 draws). Night only: the renderer
//! skips the passes in Blueprint. The textures are made again on every
//! resize and quality change.

use bytemuck::{Pod, Zeroable};

use crate::renderer::PhysicalSize;
use crate::renderer::frame::FrameStats;
use crate::renderer::quality::Bloom;

/// Bloom keeps colour x emission above this (linear, brightest channel).
pub const BLOOM_THRESHOLD: f32 = 0.25;
/// Width of the soft knee below the threshold.
pub const BLOOM_KNEE: f32 = 0.2;
/// How strongly the summed bloom is added to the scene, divided by the
/// number of levels summed.
pub const BLOOM_INTENSITY: f32 = 0.8;

/// Uniforms of one bloom draw. Layout matches `Bloom` in `bloom.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BloomUniform {
    params: [f32; 4],
}

/// The size of each level for a target of `size`: the first is
/// `bloom.first_divisor()` times smaller per side (rounded up), each next
/// one half the one before, never below 1 x 1.
#[must_use]
pub fn level_sizes(bloom: Bloom, size: PhysicalSize) -> Vec<PhysicalSize> {
    let d = bloom.first_divisor();
    let mut w = size.width.max(1).div_ceil(d);
    let mut h = size.height.max(1).div_ceil(d);
    let mut out = Vec::new();
    for _ in 0..bloom.levels() {
        out.push(PhysicalSize::new(w.max(1), h.max(1)));
        w = w.div_ceil(2);
        h = h.div_ceil(2);
    }
    out
}

/// Bytes of the bloom textures at `size`, `bytes_per_pixel` each.
#[must_use]
pub fn bloom_bytes(bloom: Bloom, size: PhysicalSize, bytes_per_pixel: u64) -> u64 {
    let levels = level_sizes(bloom, size);
    let px = |s: &PhysicalSize| u64::from(s.width) * u64::from(s.height);
    // Every level down, and every level but the smallest up.
    let down: u64 = levels.iter().map(px).sum();
    let up: u64 = levels.iter().rev().skip(1).map(px).sum();
    (down + up) * bytes_per_pixel
}

/// One draw: its pipeline, bind group and target.
struct Step {
    pipeline: usize,
    bind_group: wgpu::BindGroup,
    target: wgpu::TextureView,
}

/// Pipelines (made once) and the chain for the current size and level.
pub(in crate::renderer) struct BloomPass {
    format: wgpu::TextureFormat,
    down_layout: wgpu::BindGroupLayout,
    up_layout: wgpu::BindGroupLayout,
    /// Prefilter, down, up.
    pipelines: [wgpu::RenderPipeline; 3],
    sampler: wgpu::Sampler,
    bloom: Bloom,
    steps: Vec<Step>,
    /// The top of the up chain, which the tone map reads.
    output: Option<wgpu::TextureView>,
    /// Kept alive for the bind groups.
    _uniforms: Vec<wgpu::Buffer>,
}

impl BloomPass {
    /// The texture format of the chain: `Rg11b10Ufloat` (half the memory)
    /// when the device can render to it, else `Rgba16Float`.
    pub(in crate::renderer) fn chain_format(device: &wgpu::Device) -> wgpu::TextureFormat {
        if device
            .features()
            .contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE)
        {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            wgpu::TextureFormat::Rgba16Float
        }
    }

    pub(in crate::renderer) fn new(device: &wgpu::Device) -> Self {
        let format = Self::chain_format(device);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bloom shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/bloom.wgsl").into()),
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let mut entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<BloomUniform>() as u64),
                },
                count: None,
            },
            texture_entry(1),
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        let down_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom down layout"),
            entries: &entries,
        });
        entries.push(texture_entry(3));
        let up_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom up layout"),
            entries: &entries,
        });
        let pipeline = |label, layout: &wgpu::BindGroupLayout, entry| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_bloom"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipelines = [
            pipeline("bloom prefilter", &down_layout, "fs_prefilter"),
            pipeline("bloom down", &down_layout, "fs_down"),
            pipeline("bloom up", &up_layout, "fs_up"),
        ];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bloom sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            format,
            down_layout,
            up_layout,
            pipelines,
            sampler,
            bloom: Bloom::Off,
            steps: Vec::new(),
            output: None,
            _uniforms: Vec::new(),
        }
    }

    /// The chain's texture format.
    pub(in crate::renderer) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// The texture the tone map adds to the scene; `None` with bloom off.
    pub(in crate::renderer) fn output(&self) -> Option<&wgpu::TextureView> {
        self.output.as_ref()
    }

    /// Draws per frame with the chain as built.
    pub(in crate::renderer) fn draw_calls(&self) -> u32 {
        self.steps.len() as u32
    }

    /// Builds the chain for `bloom` reading `hdr` (of `size`), or drops it
    /// with [`Bloom::Off`].
    pub(in crate::renderer) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        hdr: Option<&wgpu::TextureView>,
        size: PhysicalSize,
        bloom: Bloom,
    ) {
        self.steps.clear();
        self._uniforms.clear();
        self.output = None;
        let Some(hdr) = hdr else {
            self.bloom = Bloom::Off;
            return;
        };
        self.bloom = bloom;
        let sizes = level_sizes(bloom, size);
        if sizes.is_empty() {
            return;
        }
        let texture = |label, s: PhysicalSize| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: s.width,
                        height: s.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let down: Vec<_> = sizes.iter().map(|&s| texture("bloom down", s)).collect();
        // up[i] for every level but the smallest, whose down texture is
        // the bottom of the up chain.
        let up: Vec<_> = sizes[..sizes.len() - 1]
            .iter()
            .map(|&s| texture("bloom up", s))
            .collect();
        let step_of = |s: PhysicalSize, scale: f32| {
            [
                scale / s.width.max(1) as f32,
                scale / s.height.max(1) as f32,
                BLOOM_THRESHOLD,
                BLOOM_KNEE,
            ]
        };
        let mut uniforms = Vec::new();
        let mut make_group = |layout: &wgpu::BindGroupLayout,
                              params: [f32; 4],
                              source: &wgpu::TextureView,
                              own: Option<&wgpu::TextureView>| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bloom uniforms"),
                size: size_of::<BloomUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&buffer, 0, bytemuck::bytes_of(&BloomUniform { params }));
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ];
            if let Some(own) = own {
                entries.push(wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(own),
                });
            }
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom"),
                layout,
                entries: &entries,
            });
            uniforms.push(buffer);
            group
        };
        let mut steps = Vec::new();
        // Down: the prefilter from the scene, then level to level. The
        // prefilter steps over one source texel per 2x reduction.
        let first_scale = bloom.first_divisor() as f32 / 2.0;
        steps.push(Step {
            pipeline: 0,
            bind_group: make_group(&self.down_layout, step_of(size, first_scale), hdr, None),
            target: down[0].clone(),
        });
        for i in 1..sizes.len() {
            steps.push(Step {
                pipeline: 1,
                bind_group: make_group(
                    &self.down_layout,
                    step_of(sizes[i - 1], 1.0),
                    &down[i - 1],
                    None,
                ),
                target: down[i].clone(),
            });
        }
        // Up: from the smallest level to the first, each adding its own.
        for i in (0..up.len()).rev() {
            let below = if i + 1 == up.len() {
                &down[i + 1]
            } else {
                &up[i + 1]
            };
            steps.push(Step {
                pipeline: 2,
                bind_group: make_group(
                    &self.up_layout,
                    step_of(sizes[i + 1], 1.0),
                    below,
                    Some(&down[i]),
                ),
                target: up[i].clone(),
            });
        }
        self.output = Some(up.first().cloned().unwrap_or_else(|| down[0].clone()));
        self._uniforms = uniforms;
        self.steps = steps;
    }

    /// Records every bloom draw, each in its own render pass.
    pub(in crate::renderer) fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        stats: &mut FrameStats,
    ) {
        for step in &self.steps {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &step.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Every pixel is written.
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipelines[step.pipeline]);
            pass.set_bind_group(0, &step.bind_group, &[]);
            pass.draw(0..3, 0..1);
            stats.draw_calls += 1;
            stats.post_draw_calls += 1;
            stats.bloom_draw_calls += 1;
        }
    }

    /// The weight the tone map gives the bloom texture.
    pub(in crate::renderer) fn intensity(&self) -> f32 {
        match self.bloom.levels() {
            0 => 0.0,
            n => BLOOM_INTENSITY / n as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_layout_matches_shader() {
        assert_eq!(size_of::<BloomUniform>(), 16);
    }

    #[test]
    fn level_sizes_halve_from_the_first() {
        let s = |w, h| PhysicalSize::new(w, h);
        assert_eq!(
            level_sizes(Bloom::Full, s(2560, 1440)),
            vec![
                s(1280, 720),
                s(640, 360),
                s(320, 180),
                s(160, 90),
                s(80, 45)
            ]
        );
        assert_eq!(
            level_sizes(Bloom::Half, s(2560, 1440)),
            vec![s(640, 360), s(320, 180), s(160, 90)]
        );
        assert!(level_sizes(Bloom::Off, s(2560, 1440)).is_empty());
        // Tiny and odd targets never reach zero.
        assert_eq!(
            level_sizes(Bloom::Full, s(3, 1)),
            vec![s(2, 1), s(1, 1), s(1, 1), s(1, 1), s(1, 1)]
        );
        assert_eq!(level_sizes(Bloom::Half, s(0, 0))[0], s(1, 1));
    }

    #[test]
    fn memory_at_the_gate_size() {
        let gate = PhysicalSize::new(2560, 1440);
        // Rgba16Float: about 19.6 MB for full bloom, 4.7 MB for half;
        // Rg11b10Ufloat halves both.
        let full = bloom_bytes(Bloom::Full, gate, 8);
        let px: u64 = 1280 * 720 + 640 * 360 + 320 * 180 + 160 * 90;
        assert_eq!(full, (px + 80 * 45) * 8 + px * 8);
        assert_eq!(full / 100_000, 196);
        assert_eq!(bloom_bytes(Bloom::Half, gate, 8) / 100_000, 47);
        assert_eq!(bloom_bytes(Bloom::Off, gate, 8), 0);
    }
}
