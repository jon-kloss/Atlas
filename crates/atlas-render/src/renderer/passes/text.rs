//! The text pass (#110): glyph quads from the baked distance field pages,
//! one instanced draw per font page, over the scene with no depth test and
//! premultiplied alpha blending. Recorded into the map render pass after
//! the scene.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4};

use crate::camera::camera_relative;
use crate::renderer::frame::FrameStats;
use crate::renderer::target::DEPTH_FORMAT;
use crate::text::{Font, FontFace, PlacedText, TextAnchor, page_rgba};

/// Uniforms. Layout matches `TextGlobals` in `text.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TextGlobals {
    view_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    atlas: [f32; 4],
}

/// One glyph instance. Layout matches `GlyphIn` in `text.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GlyphInstance {
    anchor: [f32; 4],
    rect: [f32; 4],
    uv: [f32; 4],
    color: u32,
    halo: u32,
}

/// Room for at least this many glyphs before the instance buffer grows.
const INITIAL_GLYPHS: u64 = 2048;

struct FacePage {
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    /// Distance range and page size, for the uniforms.
    atlas: [f32; 4],
}

pub(in crate::renderer) struct TextPass {
    pipeline: wgpu::RenderPipeline,
    pages: Vec<FacePage>,
    instances: wgpu::Buffer,
    capacity: u64,
    scratch: Vec<GlyphInstance>,
    /// Instance range of each face in `instances`, written by `prepare`.
    ranges: [std::ops::Range<u64>; 2],
}

impl TextPass {
    /// Builds the pipeline for `color_format` and uploads both font pages.
    pub(in crate::renderer) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("text shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/text.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("text layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<TextGlobals>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("text pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<GlyphInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x4,
                1 => Float32x4,
                2 => Float32x4,
                3 => Uint32,
                4 => Uint32
            ],
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("text"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_text"),
                compilation_options: Default::default(),
                buffers: &[Some(instance_layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            // The map pass has a depth attachment: declare it, but never
            // test or write it, so labels draw over the buildings.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_text"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("text page sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let pages = FontFace::ALL
            .iter()
            .map(|&face| {
                let font = Font::get(face);
                let (rgba, width, height) = page_rgba(face);
                let size = wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                };
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("text page"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    // Distances, not colours: linear, never sRGB.
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    size,
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let globals = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("text globals"),
                    size: size_of::<TextGlobals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("text page"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                });
                FacePage {
                    bind_group,
                    globals,
                    atlas: [font.range_px, width as f32, height as f32, 0.0],
                }
            })
            .collect();
        let instances = create_instances(device, INITIAL_GLYPHS);
        Self {
            pipeline,
            pages,
            instances,
            capacity: INITIAL_GLYPHS,
            scratch: Vec::new(),
            ranges: [0..0, 0..0],
        }
    }

    /// Writes the uniforms and this frame's glyph instances, world anchors
    /// made relative to `eye`.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        text: &PlacedText,
        view_proj: Mat4,
        eye: DVec3,
        size: [u32; 2],
        scale: f32,
        encode_srgb: bool,
    ) {
        self.scratch.clear();
        for (face, glyphs) in text.faces.iter().enumerate() {
            let start = self.scratch.len() as u64;
            self.scratch.extend(glyphs.iter().map(|g| GlyphInstance {
                anchor: match g.anchor {
                    TextAnchor::World(p) => camera_relative(p, eye).extend(0.0).to_array(),
                    TextAnchor::Screen(p) => [p.x, p.y, 0.0, 1.0],
                },
                rect: g.rect,
                uv: g.uv,
                color: g.color,
                halo: g.halo,
            }));
            self.ranges[face] = start..self.scratch.len() as u64;
        }
        if self.scratch.is_empty() {
            return;
        }
        let needed = self.scratch.len() as u64;
        if needed > self.capacity {
            self.capacity = needed.next_power_of_two();
            self.instances = create_instances(device, self.capacity);
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&self.scratch));
        for page in &self.pages {
            let globals = TextGlobals {
                view_proj: view_proj.to_cols_array_2d(),
                viewport: [
                    size[0].max(1) as f32,
                    size[1].max(1) as f32,
                    scale,
                    if encode_srgb { 1.0 } else { 0.0 },
                ],
                atlas: page.atlas,
            };
            queue.write_buffer(&page.globals, 0, bytemuck::bytes_of(&globals));
        }
    }

    /// Records one instanced draw per face that has glyphs. `prepare` must
    /// have been called with the same text this frame.
    pub(in crate::renderer) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        stats: &mut FrameStats,
    ) {
        let stride = size_of::<GlyphInstance>() as u64;
        let mut bound = false;
        for (page, range) in self.pages.iter().zip(&self.ranges) {
            let count = range.end - range.start;
            if count == 0 {
                continue;
            }
            if !bound {
                pass.set_pipeline(&self.pipeline);
                bound = true;
            }
            pass.set_bind_group(0, &page.bind_group, &[]);
            // Offset the binding rather than using a first instance, which
            // WebGL2 lacks.
            pass.set_vertex_buffer(
                0,
                self.instances
                    .slice(range.start * stride..range.end * stride),
            );
            pass.draw(0..4, 0..count as u32);
            stats.draw_calls += 1;
            stats.text_draw_calls += 1;
            stats.glyphs += count as u32;
        }
    }
}

fn create_instances(device: &wgpu::Device, glyphs: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("glyph instances"),
        size: glyphs * size_of::<GlyphInstance>() as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_shader() {
        assert_eq!(size_of::<TextGlobals>(), 96);
        assert_eq!(size_of::<GlyphInstance>(), 56);
    }
}
