//! The map scene pass: the ground, then plates, merged blocks and buildings
//! as instanced draws, one per batch with that batch's shape mesh. Owns its
//! pipelines, uniforms and the shape meshes.

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4};
use wgpu::util::DeviceExt;

use crate::camera::{MapCamera, camera_relative};
use crate::instance::{BlockInstance, BlockRole, BuildingInstance, PLOT_INSET};
use crate::renderer::buffers::{BufferId, BufferKind, InstanceBuffer};
use crate::renderer::floors::FloorTexture;
use crate::renderer::frame::{BuildingBatch, FrameStats};
use crate::renderer::mesh::{MeshKind, MeshVertex, Meshes};
use crate::renderer::target::DEPTH_FORMAT;
use crate::theme::{Theme, linear};
use atlas_scene::{BatchFade, SHAPE_COUNT, Shape};

/// Uniforms shared by every draw. Layout matches `Globals` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
    params: [f32; 4],
    ground: [f32; 4],
    /// x: map style (0 Night glass, 1 Blueprint ink), y: outline width in
    /// physical pixels, z: glass, w: rim.
    style: [f32; 4],
    /// x: ambient, y: fill lift; zw unused.
    look: [f32; 4],
    /// Linear ink colour of Blueprint outlines.
    ink: [f32; 4],
    /// x: facade floors factor, 0 off to 1 fully drawn; yzw: linear accent
    /// colour of lit floors (#107).
    floors: [f32; 4],
    /// x: flat, 0 for the 3D map to 1 for the 2D map; y: scale of the
    /// class lifts; zw unused.
    view_mode: [f32; 4],
    /// x: pick word of the hovered item, y: of the selected item, 0 for
    /// none (#109); zw unused.
    highlight: [u32; 4],
}

/// Per-draw uniform: batch origin minus camera eye in xyz; w is 1 for a
/// plate draw, else 0; and the cross-fade. Layout matches `Draw` in the
/// shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawUniform {
    offset: [f32; 4],
    /// x: fade progress, y: side (0 solid, 1 incoming, 2 outgoing).
    fade: [f32; 4],
}

impl DrawUniform {
    fn new(offset: [f32; 3], plate: f32, fade: BatchFade) -> Self {
        let (t, side) = match fade {
            BatchFade::Solid => (1.0, 0.0),
            BatchFade::In(t) => (t, 1.0),
            BatchFade::Out(t) => (t, 2.0),
        };
        DrawUniform {
            offset: [offset[0], offset[1], offset[2], plate],
            fade: [t, side, 0.0, 0.0],
        }
    }
}

/// The animated values of one frame.
#[derive(Clone, Copy, Debug)]
pub(in crate::renderer) struct Animated {
    /// 0 draws lens set `a`, 1 set `b`.
    pub lens_blend: f32,
    /// Facade floors, 0 off to 1 fully drawn.
    pub floors_factor: f32,
    /// 0 the 3D map, 1 the flat 2D map.
    pub flat: f32,
    /// Scale of the 2D map's class lifts.
    pub lift_scale: f32,
}

/// Up to this distance in cells the 2D class lifts are drawn as they are.
/// Beyond it, in perspective, they grow with the distance: the depth step
/// between two lifts is about `near * lift / distance²` with the near plane
/// at a hundredth of the distance, and the camera-relative height of a lift
/// loses `distance * 2^-24` cells in `f32`, so fixed lifts would merge far
/// away. Scaled, they stay a fixed share of the distance: still far under a
/// pixel, and apart in depth at any distance.
const LIFT_FULL_DISTANCE: f64 = 1.0e4;

/// The lift scale for `camera`: 1 in the orthographic 2D view, whose depth
/// does not depend on distance (`TOP_DOWN_DEPTH`).
pub(in crate::renderer) fn lift_scale(camera: &MapCamera) -> f32 {
    match camera.projection {
        crate::Projection::TopDown => 1.0,
        crate::Projection::Perspective => (camera.distance / LIFT_FULL_DISTANCE).max(1.0) as f32,
    }
}

/// Room for at least this many draws before the per-draw buffer grows.
const INITIAL_DRAW_SLOTS: u64 = 256;

/// A batch that will be drawn, with the buffer it names.
pub(in crate::renderer) type Drawn<'a> = (&'a BuildingBatch, &'a InstanceBuffer);

pub(in crate::renderer) struct ScenePass {
    building_pipeline: wgpu::RenderPipeline,
    /// Ghosts: edges only, with `discard`, so kept apart from the solid
    /// buildings, which keep early depth testing. A fading ghost dithers in
    /// the same pipeline.
    ghost_pipeline: wgpu::RenderPipeline,
    block_pipeline: wgpu::RenderPipeline,
    /// Fading buildings and blocks (#112): the same, with an ordered-dither
    /// `discard`, used only for batches that fade so the rest keep early
    /// depth testing.
    building_fade_pipeline: wgpu::RenderPipeline,
    block_fade_pipeline: wgpu::RenderPipeline,
    ground_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_layout: wgpu::BindGroupLayout,
    globals_bind_group: wgpu::BindGroup,
    /// The floor table the building fragment shader reads (#107).
    floors: FloorTexture,
    draw_layout: wgpu::BindGroupLayout,
    draw_buffer: wgpu::Buffer,
    draw_bind_group: wgpu::BindGroup,
    draw_stride: u64,
    draw_slots: u64,
    draw_scratch: Vec<u8>,
    mesh_vertices: wgpu::Buffer,
    mesh_indices: wgpu::Buffer,
    /// Index range of each shape's mesh, by [`Shape::index`].
    shape_ranges: [std::ops::Range<u32>; SHAPE_COUNT],
    /// Index range of the box, which blocks and plates use.
    box_range: std::ops::Range<u32>,
}

/// Which pipeline a draw needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pipe {
    Building,
    Ghost,
    Block,
    BuildingFade,
    BlockFade,
}

impl ScenePass {
    /// Builds the pipelines for `color_format` at `samples` per pixel, the
    /// uniforms and the mesh.
    pub(in crate::renderer) fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        samples: u32,
    ) -> Self {
        let multisample = wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        };
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("atlas-render shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/scene.wgsl").into()),
        });

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Globals>() as u64),
                    },
                    count: None,
                },
                // The floor table: integer texels, read with `textureLoad`.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("per-draw layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x3,
                2 => Float32x2,
                3 => Uint32
            ],
        };
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<BuildingInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                4 => Float32x2,
                5 => Float32,
                6 => Float32,
                7 => Float32,
                8 => Uint32,
                9 => Uint32,
                10 => Uint32,
                11 => Uint32,
                12 => Uint32
            ],
        };

        let block_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<BlockInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                4 => Float32x2,
                5 => Float32x2,
                6 => Float32,
                7 => Float32,
                8 => Uint32,
                9 => Uint32,
                10 => Uint32
            ],
        };

        let meshes = |label: &str,
                      entry: &str,
                      fragment: &str,
                      cull_mode: Option<wgpu::Face>,
                      instances: wgpu::VertexBufferLayout| {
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
                    cull_mode,
                    ..Default::default()
                },
                depth_stencil: Some(depth_stencil.clone()),
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &color_targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let back = Some(wgpu::Face::Back);
        let building_pipeline = meshes(
            "buildings",
            "vs_building",
            "fs_building",
            back,
            instance_layout.clone(),
        );
        // A wireframe shows its far edges too: no culling.
        let building_fade_pipeline = meshes(
            "fading buildings",
            "vs_building",
            "fs_building_fade",
            back,
            instance_layout.clone(),
        );
        let ghost_pipeline = meshes("ghosts", "vs_building", "fs_ghost", None, instance_layout);
        let block_pipeline = meshes(
            "blocks",
            "vs_block",
            "fs_building",
            back,
            block_layout.clone(),
        );
        let block_fade_pipeline = meshes(
            "fading blocks",
            "vs_block",
            "fs_building_fade",
            back,
            block_layout,
        );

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
            multisample,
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
        let floors = FloorTexture::new(device);
        let globals_bind_group =
            create_globals_bind_group(device, &globals_layout, &globals_buffer, &floors);

        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let draw_stride = (size_of::<DrawUniform>() as u64).next_multiple_of(align.max(1));
        let (draw_buffer, draw_bind_group) =
            create_draw_buffer(device, &draw_layout, draw_stride, INITIAL_DRAW_SLOTS);

        let mesh = Meshes::build();
        let mesh_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shape vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mesh_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("shape indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Self {
            building_pipeline,
            ghost_pipeline,
            block_pipeline,
            building_fade_pipeline,
            block_fade_pipeline,
            ground_pipeline,
            globals_buffer,
            globals_layout,
            globals_bind_group,
            floors,
            draw_layout,
            draw_buffer,
            draw_bind_group,
            draw_stride,
            draw_slots: INITIAL_DRAW_SLOTS,
            draw_scratch: Vec::new(),
            mesh_vertices,
            mesh_indices,
            shape_ranges: mesh.shape_ranges(),
            box_range: mesh.range(MeshKind::Box),
        }
    }

    /// Builds the pipelines again for a new colour format or sample count
    /// (a quality change, #113), keeping the floor table.
    pub(in crate::renderer) fn rebuild(
        &mut self,
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        samples: u32,
    ) {
        let mut next = Self::new(device, color_format, samples);
        std::mem::swap(&mut next.floors, &mut self.floors);
        next.globals_bind_group = create_globals_bind_group(
            device,
            &next.globals_layout,
            &next.globals_buffer,
            &next.floors,
        );
        *self = next;
    }

    /// Writes the shared uniforms for one frame.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::renderer) fn write_globals(
        &self,
        queue: &wgpu::Queue,
        view_proj: Mat4,
        distance: f64,
        animated: Animated,
        encode_srgb: bool,
        write_emission: bool,
        theme: &Theme,
        highlight: [u32; 2],
    ) {
        let [gr, gg, gb] = linear(theme.ground);
        let [ir, ig, ib] = linear(theme.ink());
        let [ar, ag, ab] = linear(theme.accent);
        let light = glam::Vec3::new(0.35, 0.55, 0.76).normalize();
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            light_dir: [light.x, light.y, light.z, 0.0],
            params: [
                animated.lens_blend,
                PLOT_INSET,
                (distance * 1000.0).max(10_000.0) as f32,
                if encode_srgb { 1.0 } else { 0.0 },
            ],
            ground: [gr as f32, gg as f32, gb as f32, 1.0],
            style: [
                theme.style.shader_value(),
                theme.outline_px,
                theme.glass,
                theme.rim,
            ],
            look: [theme.ambient, theme.fill_lift, 0.0, 0.0],
            ink: [ir as f32, ig as f32, ib as f32, 1.0],
            floors: [animated.floors_factor, ar as f32, ag as f32, ab as f32],
            view_mode: [
                animated.flat,
                animated.lift_scale,
                if write_emission { 1.0 } else { 0.0 },
                0.0,
            ],
            highlight: [highlight[0], highlight[1], 0, 0],
        };
        queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
    }

    /// Writes floor table words at word `offset` (#107), growing the table
    /// up to `max_rows` rows.
    pub(in crate::renderer) fn write_floors(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        max_rows: u32,
        offset: u32,
        words: &[u32],
    ) {
        if self.floors.write(device, queue, max_rows, offset, words) {
            self.globals_bind_group = create_globals_bind_group(
                device,
                &self.globals_layout,
                &self.globals_buffer,
                &self.floors,
            );
        }
    }

    /// The floor table, which the pick pass reads too (#109).
    pub(in crate::renderer) fn floors_view(&self) -> &wgpu::TextureView {
        &self.floors.view
    }

    /// Rows the floor table texture has.
    pub(in crate::renderer) fn floor_rows(&self) -> u32 {
        self.floors.rows()
    }

    /// Reads the floor table back (tests).
    pub(in crate::renderer) fn read_floors(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Vec<u32>, String> {
        self.floors.read(device, queue)
    }

    /// Writes the per-draw offsets: slot 0 is the ground, then one per drawn
    /// batch. Grows the per-draw buffer when needed.
    pub(in crate::renderer) fn write_draws(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &MapCamera,
        eye: DVec3,
        drawn: &[Drawn<'_>],
    ) {
        let slots = drawn.len() as u64 + 1;
        if slots > self.draw_slots {
            let new_slots = slots.next_power_of_two();
            (self.draw_buffer, self.draw_bind_group) =
                create_draw_buffer(device, &self.draw_layout, self.draw_stride, new_slots);
            self.draw_slots = new_slots;
        }
        let stride = self.draw_stride as usize;
        self.draw_scratch.clear();
        self.draw_scratch.resize(slots as usize * stride, 0);
        let ground_rel = camera_relative(camera.target.extend(0.0), eye);
        write_slot(
            &mut self.draw_scratch,
            0,
            stride,
            DrawUniform::new(ground_rel.to_array(), 0.0, BatchFade::Solid),
        );
        for (i, (batch, entry)) in drawn.iter().enumerate() {
            let rel = camera_relative(batch.origin, eye);
            let plate = f32::from(u8::from(entry.kind == BufferKind::Blocks(BlockRole::Plate)));
            write_slot(
                &mut self.draw_scratch,
                i + 1,
                stride,
                DrawUniform::new(rel.to_array(), plate, batch.fade),
            );
        }
        queue.write_buffer(&self.draw_buffer, 0, &self.draw_scratch);
    }

    /// Records the ground and every drawn batch into `pass`, counting draws
    /// and instances into `stats`. [`ScenePass::write_draws`] must have been
    /// called with the same `drawn`.
    pub(in crate::renderer) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        drawn: &[Drawn<'_>],
        stats: &mut FrameStats,
    ) {
        let stride = self.draw_stride as usize;
        pass.set_bind_group(0, &self.globals_bind_group, &[]);

        pass.set_pipeline(&self.ground_pipeline);
        pass.set_bind_group(1, &self.draw_bind_group, &[0]);
        pass.draw(0..4, 0..1);
        stats.draw_calls += 1;

        if drawn.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.mesh_vertices.slice(..));
        pass.set_index_buffer(self.mesh_indices.slice(..), wgpu::IndexFormat::Uint16);
        let mut bound: Option<BufferId> = None;
        let mut pipe_bound: Option<Pipe> = None;
        for (i, (batch, entry)) in drawn.iter().enumerate() {
            let fading = batch.fade != BatchFade::Solid;
            let (pipe, range) = match entry.kind {
                BufferKind::Blocks(_) if fading => (Pipe::BlockFade, self.box_range.clone()),
                BufferKind::Blocks(_) => (Pipe::Block, self.box_range.clone()),
                BufferKind::Buildings => (
                    if batch.shape == Shape::Ghost {
                        Pipe::Ghost
                    } else if fading {
                        Pipe::BuildingFade
                    } else {
                        Pipe::Building
                    },
                    self.shape_ranges[batch.shape.index()].clone(),
                ),
            };
            if pipe_bound != Some(pipe) {
                pass.set_pipeline(match pipe {
                    Pipe::Building => &self.building_pipeline,
                    Pipe::Ghost => &self.ghost_pipeline,
                    Pipe::Block => &self.block_pipeline,
                    Pipe::BuildingFade => &self.building_fade_pipeline,
                    Pipe::BlockFade => &self.block_fade_pipeline,
                });
                pipe_bound = Some(pipe);
            }
            if bound != Some(batch.buffer) {
                pass.set_vertex_buffer(1, entry.buffer.slice(..));
                bound = Some(batch.buffer);
            }
            let offset = ((i + 1) * stride) as u32;
            pass.set_bind_group(1, &self.draw_bind_group, &[offset]);
            pass.draw_indexed(range, 0, batch.instances.clone());
            stats.draw_calls += 1;
            let count = batch.instances.end - batch.instances.start;
            match entry.kind {
                BufferKind::Blocks(BlockRole::Plate) => stats.plate_instances += count,
                _ => stats.instances += count,
            }
        }
    }
}

fn write_slot(scratch: &mut [u8], slot: usize, stride: usize, uniform: DrawUniform) {
    let start = slot * stride;
    scratch[start..start + size_of::<DrawUniform>()].copy_from_slice(bytemuck::bytes_of(&uniform));
}

fn create_globals_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
    floors: &FloorTexture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&floors.view),
            },
        ],
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_layouts_match_shader() {
        assert_eq!(size_of::<Globals>(), 208);
        assert_eq!(std::mem::offset_of!(Globals, ground), 96);
        assert_eq!(std::mem::offset_of!(Globals, style), 112);
        assert_eq!(std::mem::offset_of!(Globals, look), 128);
        assert_eq!(std::mem::offset_of!(Globals, ink), 144);
        assert_eq!(std::mem::offset_of!(Globals, floors), 160);
        assert_eq!(std::mem::offset_of!(Globals, view_mode), 176);
        assert_eq!(std::mem::offset_of!(Globals, highlight), 192);
        // One uniform buffer, well under WebGL2's 16 KiB binding limit.
        assert!(size_of::<Globals>() <= 16 * 1024);
        assert_eq!(size_of::<DrawUniform>(), 32);
    }
}
