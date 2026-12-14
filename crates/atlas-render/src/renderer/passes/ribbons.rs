//! The ribbon pass (#437, SDD 6, 18.5): highways drawn as strips along
//! curves evaluated in the vertex shader (`ribbon.wgsl`), one instance per
//! [`Ribbon`], recorded into the map pass after the buildings so ribbons
//! share its depth, anti-aliasing, bloom and tone map.
//!
//! The instance buffer holds the `atlas_scene` ribbon records exactly as
//! [`RibbonSet::to_bytes`] writes them (record version 1, 84 bytes): the
//! pass reads that layout and changes nothing in it. The records are
//! uploaded in two groups, each still strongest first: solid ribbons, then
//! broken ones (Possible, dashed; Generates, dotted), which take a pipeline
//! with `discard`. So the pass is at most [`RIBBON_MAX_DRAWS`] draws, kept
//! back from building selection while ribbons are held.
//!
//! In 3D the ribbons are opaque. In 2D they lie flat over the plates and
//! buildings at [`FLAT_OPACITY`], a constant blend (#437: the cheapest of the
//! three answers to straight segments over sibling plates; routing along
//! the streets would be a scene story). Alpha keeps the larger emission, so
//! Night's bloom still reads the ribbons' glow.

use std::ops::Range;

use atlas_core::EdgeKind;
use atlas_scene::ribbons::{
    ConfidenceClass, MAX_RIBBONS, RIBBON_BYTES, RIBBON_RECORD_VERSION, Ribbon, RibbonSet,
};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4};

use crate::camera::{MapCamera, camera_relative};
use crate::governor::RibbonDetail;
use crate::renderer::frame::FrameStats;
use crate::renderer::target::DEPTH_FORMAT;
use crate::theme::{Theme, linear};

/// The most draws the ribbon pass takes in a frame: one for solid ribbons,
/// one for dashed and dotted ones. Kept back from building selection while
/// ribbons are held (decision 0004).
pub const RIBBON_MAX_DRAWS: u32 = 2;

/// Segments each ribbon's strip is cut into; `SEGMENTS` in `ribbon.wgsl`.
pub const RIBBON_SEGMENTS: u32 = 32;

/// Vertices drawn per ribbon: two triangles per segment.
pub const RIBBON_VERTICES: u32 = RIBBON_SEGMENTS * 6;

/// Opacity of ribbons in the 2D map; 1 in 3D, between during the switch.
pub const FLAT_OPACITY: f32 = 0.55;

/// Pulses repeat every this many seconds (`PULSE_PX / PULSE_SPEED_PX` in
/// the shader), so the clock handed to the shader wraps at a whole number
/// of periods and keeps its precision however long the app runs.
const PULSE_PERIOD_S: f64 = 160.0 / 120.0;
const PULSE_WRAP_S: f64 = PULSE_PERIOD_S * 300.0;

// The record the pass reads (`RibbonSet::to_bytes`).
const _: () = {
    assert!(RIBBON_RECORD_VERSION == 1);
    assert!(RIBBON_BYTES == 84);
};

/// Uniforms. Layout matches `Ribbons` in `ribbon.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RibbonGlobals {
    view_proj: [[f32; 4]; 4],
    origin: [f32; 4],
    viewport: [f32; 4],
    motion: [f32; 4],
    look: [f32; 4],
    kinds: [[f32; 4]; 13],
    mark: [f32; 4],
}

/// Whether a ribbon is drawn broken: dashed (Possible) or dotted
/// (Generates, SDD 6.1).
#[must_use]
pub fn ribbon_is_broken(r: &Ribbon) -> bool {
    r.class == ConfidenceClass::Dashed || r.kind == EdgeKind::Generates
}

/// The ribbons the pass holds, in upload order, and its two draw ranges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RibbonLayout {
    /// At most [`MAX_RIBBONS`]: solid ones, then broken ones, each group
    /// strongest first.
    pub ribbons: Vec<Ribbon>,
    /// How many of `ribbons` are solid.
    pub solid: u32,
    /// Of each group, how many are among the strongest half of all
    /// ([`RibbonDetail::Thin`]).
    pub strong: [u32; 2],
}

impl RibbonLayout {
    /// Lays out `ribbons` (strongest first, as a [`RibbonSet`] holds them):
    /// the first [`MAX_RIBBONS`] are kept.
    #[must_use]
    pub fn new(ribbons: &[Ribbon]) -> Self {
        let kept = &ribbons[..ribbons.len().min(MAX_RIBBONS)];
        let half = RibbonDetail::Thin.keep(kept.len() as u32) as usize;
        let mut out = Vec::with_capacity(kept.len());
        let mut strong = [0u32; 2];
        for (group, broken) in [false, true].into_iter().enumerate() {
            for (i, r) in kept.iter().enumerate() {
                if ribbon_is_broken(r) == broken {
                    out.push(*r);
                    if i < half {
                        strong[group] += 1;
                    }
                }
            }
        }
        let solid = kept.iter().filter(|r| !ribbon_is_broken(r)).count() as u32;
        RibbonLayout {
            ribbons: out,
            solid,
            strong,
        }
    }

    /// Instance ranges drawn at `detail`: solid, then broken.
    #[must_use]
    pub fn ranges(&self, detail: RibbonDetail) -> [Range<u32>; 2] {
        let total = self.ribbons.len() as u32;
        let (a, b) = match detail {
            RibbonDetail::Thin => (self.strong[0], self.strong[1]),
            _ => (self.solid, total - self.solid),
        };
        [0..a, self.solid..self.solid + b]
    }

    /// The records as the GPU reads them.
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        RibbonSet {
            ribbons: self.ribbons.clone(),
            stats: Default::default(),
        }
        .to_bytes()
    }
}

/// What one frame of ribbons is drawn with.
pub(in crate::renderer) struct RibbonFrame<'a> {
    pub camera: &'a MapCamera,
    pub view_proj: Mat4,
    pub eye: DVec3,
    pub size: [u32; 2],
    pub flat: f32,
    pub lift_scale: f32,
    pub clock_ms: f64,
    /// Pulses requested (a focus or a tool is active).
    pub pulses: bool,
    /// Pulses move; off with reduced motion: static arrows.
    pub moving: bool,
    pub detail: RibbonDetail,
    pub encode_srgb: bool,
    pub write_emission: bool,
    pub theme: &'a Theme,
}

pub(in crate::renderer) struct RibbonPass {
    solid: wgpu::RenderPipeline,
    broken: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    instances: Option<wgpu::Buffer>,
    set: RibbonLayout,
    /// Ranges drawn this frame, set by `prepare`.
    drawn: [Range<u32>; 2],
    opacity: f32,
}

impl RibbonPass {
    /// Builds the pipelines for `color_format` at `samples` per pixel.
    pub(in crate::renderer) fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ribbon layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<RibbonGlobals>() as u64),
                },
                count: None,
            }],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ribbon globals"),
            size: size_of::<RibbonGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ribbon globals"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let (solid, broken) = pipelines(device, &layout, color_format, samples);
        Self {
            solid,
            broken,
            layout,
            globals,
            bind_group,
            instances: None,
            set: RibbonLayout::default(),
            drawn: [0..0, 0..0],
            opacity: 1.0,
        }
    }

    /// Builds the pipelines again for a new colour format or sample count,
    /// keeping the ribbons.
    pub(in crate::renderer) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        samples: u32,
    ) {
        (self.solid, self.broken) = pipelines(device, &self.layout, color_format, samples);
    }

    /// Replaces the ribbons drawn.
    pub(in crate::renderer) fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        set: RibbonLayout,
    ) {
        let bytes = set.bytes();
        let need = bytes.len() as u64;
        if need > 0 {
            let fits = self.instances.as_ref().is_some_and(|b| b.size() >= need);
            if !fits {
                self.instances = Some(device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ribbon instances"),
                    size: (MAX_RIBBONS * RIBBON_BYTES) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
            }
            if let Some(b) = &self.instances {
                queue.write_buffer(b, 0, &bytes);
            }
        }
        self.set = set;
    }

    /// The ribbons held.
    pub(in crate::renderer) fn layout(&self) -> &RibbonLayout {
        &self.set
    }

    /// Writes the uniforms for one frame and picks the ranges to draw.
    pub(in crate::renderer) fn prepare(&mut self, queue: &wgpu::Queue, f: &RibbonFrame<'_>) {
        self.drawn = self.set.ranges(f.detail);
        if self.set.ribbons.is_empty() {
            return;
        }
        let origin = camera_relative(DVec3::ZERO, f.eye);
        let cpp = f.camera.cells_per_pixel();
        let w_at_target = match f.camera.projection {
            crate::Projection::Perspective => f.camera.distance,
            crate::Projection::TopDown => 1.0,
        };
        let theme = f.theme;
        let kinds = std::array::from_fn(|i| {
            let k = EdgeKind::from_value(i as u8).unwrap_or(EdgeKind::Imports);
            let [r, g, b] = linear(theme.ribbon_colour(k));
            [r as f32, g as f32, b as f32, 1.0]
        });
        let [mr, mg, mb] = linear(theme.text);
        // Moving pulses only at full detail and with motion; otherwise the
        // pulses asked for are static arrows (reduced motion, or the
        // governor took them down).
        let moving = f.moving && f.detail.pulses();
        let globals = RibbonGlobals {
            view_proj: f.view_proj.to_cols_array_2d(),
            origin: [origin.x, origin.y, origin.z, f.flat],
            viewport: [
                f.size[0] as f32,
                f.size[1] as f32,
                (w_at_target / cpp) as f32,
                cpp as f32,
            ],
            motion: [
                (f.clock_ms / 1000.0).rem_euclid(PULSE_WRAP_S) as f32,
                if moving { 1.0 } else { 0.0 },
                if f.pulses { 1.0 } else { 0.0 },
                f.detail.width(),
            ],
            look: [
                f.lift_scale,
                if f.encode_srgb { 1.0 } else { 0.0 },
                if f.write_emission { 1.0 } else { 0.0 },
                theme.style.shader_value(),
            ],
            kinds,
            mark: [mr as f32, mg as f32, mb as f32, 1.0],
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        self.opacity = 1.0 - (1.0 - FLAT_OPACITY) * f.flat.clamp(0.0, 1.0);
    }

    /// Records the frame's ribbon draws into the map pass.
    pub(in crate::renderer) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        stats: &mut FrameStats,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        let stride = RIBBON_BYTES as u64;
        let mut bound = false;
        for (pipeline, range) in [&self.solid, &self.broken].into_iter().zip(&self.drawn) {
            let count = range.end - range.start;
            if count == 0 {
                continue;
            }
            if !bound {
                pass.set_bind_group(0, &self.bind_group, &[]);
                let o = f64::from(self.opacity);
                pass.set_blend_constant(wgpu::Color {
                    r: o,
                    g: o,
                    b: o,
                    a: o,
                });
                bound = true;
            }
            pass.set_pipeline(pipeline);
            // Offset the binding rather than using a first instance, which
            // WebGL2 lacks.
            pass.set_vertex_buffer(
                0,
                instances.slice(u64::from(range.start) * stride..u64::from(range.end) * stride),
            );
            pass.draw(0..RIBBON_VERTICES, 0..count);
            stats.draw_calls += 1;
            stats.ribbon_draw_calls += 1;
            stats.ribbons += count;
        }
    }
}

fn pipelines(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    samples: u32,
) -> (wgpu::RenderPipeline, wgpu::RenderPipeline) {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ribbon shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/ribbon.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ribbon pipeline layout"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    // The record of `RibbonSet::to_bytes`: ends at 8, controls at 24, the
    // four bytes of count, kind, class and direction at 72, width at 80.
    let instance_layout = wgpu::VertexBufferLayout {
        array_stride: RIBBON_BYTES as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 8,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 24,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 40,
                shader_location: 2,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 56,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint32,
                offset: 72,
                shader_location: 4,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 80,
                shader_location: 5,
            },
        ],
    };
    // Colour by the blend constant (the 2D opacity); alpha keeps the larger
    // emission for the bloom.
    let blend = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Constant,
            dst_factor: wgpu::BlendFactor::OneMinusConstant,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        },
    };
    let make = |label: &str, fragment: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_ribbon"),
                compilation_options: Default::default(),
                buffers: &[Some(instance_layout.clone())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            // Reverse depth, as the scene; equal depths pass so ribbons
            // lying at one lift in 2D all draw.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    (
        make("ribbons", "fs_ribbon"),
        make("dashed ribbons", "fs_ribbon_broken"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_scene::ribbons::{ContainerLevel, ContainerRef, Direction, MAX_CONTROLS};

    fn ribbon(count: u32, class: ConfidenceClass, kind: EdgeKind) -> Ribbon {
        Ribbon {
            from: ContainerRef::new(ContainerLevel::District, 0),
            to: ContainerRef::new(ContainerLevel::District, count),
            ends: [[0.0, 0.0], [10.0, 0.0]],
            controls: [[0.0; 2]; MAX_CONTROLS],
            control_count: 0,
            kind,
            class,
            direction: Direction::Forward,
            count,
            width: atlas_scene::ribbons::width_for(count),
        }
    }

    #[test]
    fn uniform_layout_matches_shader() {
        assert_eq!(size_of::<RibbonGlobals>(), 64 + 5 * 16 + 13 * 16);
        assert_eq!(std::mem::offset_of!(RibbonGlobals, kinds), 128);
        assert_eq!(std::mem::offset_of!(RibbonGlobals, mark), 336);
        let shader = include_str!("../../shaders/ribbon.wgsl");
        assert!(shader.contains(&format!("const SEGMENTS: u32 = {RIBBON_SEGMENTS}u;")));
        assert!(shader.contains("kinds: array<vec4<f32>, 13>"));
        assert_eq!(atlas_scene::ribbons::KIND_COUNT, 13);
    }

    #[test]
    fn records_feed_the_attributes_as_written() {
        let mut r = ribbon(5, ConfidenceClass::Thin, EdgeKind::Calls);
        r.control_count = 2;
        r.controls[0] = [3.0, 4.0];
        r.direction = Direction::Both;
        let bytes = RibbonLayout::new(&[r]).bytes();
        assert_eq!(bytes.len(), RIBBON_BYTES);
        // The shader's `info`: count, kind, class, direction, lowest first.
        let info = u32::from_le_bytes(bytes[72..76].try_into().unwrap());
        assert_eq!(info & 0xFF, 2);
        assert_eq!((info >> 8) & 0xFF, u32::from(EdgeKind::Calls.value()));
        assert_eq!((info >> 16) & 0xFF, ConfidenceClass::Thin as u32);
        assert_eq!(info >> 24, Direction::Both as u32);
        let f = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!((f(8), f(16)), (0.0, 10.0));
        assert_eq!((f(24), f(28)), (3.0, 4.0));
        assert_eq!(f(80), r.width);
    }

    #[test]
    fn layout_groups_solid_then_broken_and_keeps_150() {
        let mut set = Vec::new();
        for i in 0..200u32 {
            let class = match i % 3 {
                0 => ConfidenceClass::Solid,
                1 => ConfidenceClass::Thin,
                _ => ConfidenceClass::Dashed,
            };
            let kind = if i % 10 == 0 {
                EdgeKind::Generates
            } else {
                EdgeKind::Imports
            };
            set.push(ribbon(1000 - i, class, kind));
        }
        let l = RibbonLayout::new(&set);
        assert_eq!(l.ribbons.len(), MAX_RIBBONS);
        let solid = l.solid as usize;
        assert!(l.ribbons[..solid].iter().all(|r| !ribbon_is_broken(r)));
        assert!(l.ribbons[solid..].iter().all(ribbon_is_broken));
        // Each group keeps the strongest-first order.
        for group in [&l.ribbons[..solid], &l.ribbons[solid..]] {
            assert!(group.windows(2).all(|w| w[0].count > w[1].count));
        }
        // The first 150 were kept.
        assert!(l.ribbons.iter().all(|r| r.count > 1000 - 150));
        let [a, b] = l.ranges(RibbonDetail::Full);
        assert_eq!((a.len() + b.len()), MAX_RIBBONS);
        assert_eq!(a, 0..l.solid);
        // Thin: the strongest half, from both groups.
        let [a, b] = l.ranges(RibbonDetail::Thin);
        assert_eq!(a.len() + b.len(), 75);
        assert_eq!(b.start, l.solid);
        let span = |r: Range<u32>| r.start as usize..r.end as usize;
        let kept: Vec<u32> = l.ribbons[span(a)]
            .iter()
            .chain(&l.ribbons[span(b)])
            .map(|r| r.count)
            .collect();
        assert!(kept.iter().all(|&c| c > 1000 - 75));
        assert_eq!(l.ranges(RibbonDetail::Calm), l.ranges(RibbonDetail::Full));
    }

    #[test]
    fn broken_means_dashed_or_generates() {
        assert!(!ribbon_is_broken(&ribbon(
            1,
            ConfidenceClass::Solid,
            EdgeKind::Imports
        )));
        assert!(!ribbon_is_broken(&ribbon(
            1,
            ConfidenceClass::Thin,
            EdgeKind::Tests
        )));
        assert!(ribbon_is_broken(&ribbon(
            1,
            ConfidenceClass::Dashed,
            EdgeKind::Imports
        )));
        assert!(ribbon_is_broken(&ribbon(
            1,
            ConfidenceClass::Solid,
            EdgeKind::Generates
        )));
    }

    #[test]
    fn an_empty_set_draws_nothing() {
        let l = RibbonLayout::new(&[]);
        assert_eq!(l.ranges(RibbonDetail::Full), [0..0, 0..0]);
        assert!(l.bytes().is_empty());
    }
}
