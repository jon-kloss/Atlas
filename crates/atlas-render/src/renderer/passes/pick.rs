//! The pick pass (#109, SDD 18.5 "Picking"): what lies under one pixel, at
//! the cost of one tiny draw.
//!
//! A request draws at most [`PICK_MAX_DRAWS`] batches into a 1 x 1
//! `Rgba32Uint` colour target (red: the instance's pick word, green: the
//! floor band plus one) and a 1 x 1 depth target, through the frame's
//! view-projection with a pick matrix in front that makes the cursor pixel
//! fill the target. Its own command buffer is submitted at once, so a pick
//! works while the loop draws nothing. The pixel is copied into one of
//! [`PICK_SLOTS`] small buffers and mapped with `map_async`; the callback
//! marks the slot ready and [`Renderer::take_picks`] polls the device with
//! `PollType::Poll`, never `Wait` (SDD 18.6: the main thread never waits;
//! on the WebGPU backend `Wait` is not supported and `Poll` is a no-op, the
//! browser delivers the callback).
//!
//! The targets are always single-sample, whatever the frame uses.
//!
//! `Rgba32Uint` rather than `Rg32Uint`: WebGL2 guarantees `readPixels` of an
//! unsigned integer buffer only as `RGBA_INTEGER`, which is what wgpu's GL
//! backend reads `Rgba32Uint` with.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, Mat4, Vec4};
use wgpu::util::DeviceExt;

use crate::camera::{MapCamera, camera_relative};
use crate::instance::{BlockInstance, BuildingInstance, PLOT_INSET};
use crate::renderer::Renderer;
use crate::renderer::buffers::{BufferKind, lookup};
use crate::renderer::frame::BuildingBatch;
use crate::renderer::mesh::{MeshKind, MeshVertex, Meshes};
use crate::renderer::target::DEPTH_FORMAT;
use atlas_scene::{SHAPE_COUNT, Shape};

/// Most draws one pick issues; batches past it are not drawn.
pub const PICK_MAX_DRAWS: u32 = 8;

/// Read-back buffers: picks in flight at once. More requests wait in a
/// queue (clicks) or replace the waiting one (hover).
pub const PICK_SLOTS: usize = 4;

const PICK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
/// One `Rgba32Uint` texel.
const PIXEL_BYTES: u64 = 16;

/// Whether a request may be replaced by a newer one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickMode {
    /// The pointer moved: only the newest hover counts. A hover still
    /// waiting for a slot is replaced by a newer one, and of several hover
    /// results read back together only the newest is delivered.
    Hover,
    /// A click: never dropped, delivered in request order.
    Click,
}

/// What the pick pass read under the pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawPick {
    /// The pick word drawn there (`atlas_scene::pick`), 0 for nothing.
    pub word: u32,
    /// The facade floor band under the pixel, top band 0, when a facade
    /// with floors was hit while floors are drawn.
    pub floor: Option<u32>,
}

impl RawPick {
    fn from_texel(texel: [u32; 4]) -> RawPick {
        RawPick {
            word: texel[0],
            floor: texel[1].checked_sub(1),
        }
    }
}

/// The pick matrix: maps the clip space of a `viewport`-sized target so
/// that pixel `px` (physical pixels, origin top left, y down) fills clip
/// space. Put it in front of the view-projection.
#[must_use]
pub fn pick_matrix(px: (u32, u32), viewport: DVec2) -> Mat4 {
    let w = viewport.x.max(1.0);
    let h = viewport.y.max(1.0);
    // Clip-space centre of the pixel; y flips between window and clip.
    let cx = 2.0 * (f64::from(px.0) + 0.5) / w - 1.0;
    let cy = 1.0 - 2.0 * (f64::from(px.1) + 0.5) / h;
    Mat4::from_cols(
        Vec4::new(w as f32, 0.0, 0.0, 0.0),
        Vec4::new(0.0, h as f32, 0.0, 0.0),
        Vec4::Z,
        Vec4::new((-cx * w) as f32, (-cy * h) as f32, 0.0, 1.0),
    )
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PickGlobals {
    view_proj: [[f32; 4]; 4],
    params: [f32; 4],
    view_mode: [f32; 4],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct DrawUniform {
    offset: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Free,
    Pending,
    Mapped,
    Failed,
}

struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<Mutex<SlotState>>,
    token: u64,
    mode: PickMode,
    /// Request order, to deliver results in it.
    seq: u64,
}

impl Slot {
    fn state(&self) -> SlotState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, s: SlotState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
}

/// A request, with the lens blend, floors factor and flatness of the
/// renderer when it was asked, so a request that waits for a slot is drawn
/// as the frame it was asked over looked.
struct Job {
    camera: MapCamera,
    px: (u32, u32),
    token: u64,
    mode: PickMode,
    seq: u64,
    batches: Vec<BuildingBatch>,
    lens_blend: f32,
    floors_factor: f32,
    flat: f32,
}

pub(in crate::renderer) struct PickPass {
    building_pipeline: wgpu::RenderPipeline,
    ghost_pipeline: wgpu::RenderPipeline,
    block_pipeline: wgpu::RenderPipeline,
    globals_buffer: wgpu::Buffer,
    globals_layout: wgpu::BindGroupLayout,
    draw_buffer: wgpu::Buffer,
    draw_bind_group: wgpu::BindGroup,
    draw_stride: u64,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    mesh_vertices: wgpu::Buffer,
    mesh_indices: wgpu::Buffer,
    shape_ranges: [std::ops::Range<u32>; SHAPE_COUNT],
    box_range: std::ops::Range<u32>,
    slots: Vec<Slot>,
    clicks: VecDeque<Job>,
    hover: Option<Job>,
    /// Results known without the GPU (a pixel off the target).
    ready: Vec<(u64, PickMode, u64, RawPick)>,
    next_seq: u64,
    /// Picks drawn since the last frame took the count, and the most draws
    /// any of them took.
    picks_since_frame: u32,
    max_draws_since_frame: u32,
}

impl PickPass {
    pub(in crate::renderer) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pick shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/pick.wgsl").into()),
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pick globals layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<PickGlobals>() as u64),
                    },
                    count: None,
                },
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
            label: Some("pick per-draw layout"),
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pick pipeline layout"),
            bind_group_layouts: &[Some(&globals_layout), Some(&draw_layout)],
            immediate_size: 0,
        });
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
        let building_layout = wgpu::VertexBufferLayout {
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
        let targets = [Some(wgpu::ColorTargetState {
            format: PICK_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let pipeline = |label: &str,
                        entry: &str,
                        cull_mode: Option<wgpu::Face>,
                        instances: wgpu::VertexBufferLayout| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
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
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                // Single-sample whatever the frame uses.
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_pick"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let back = Some(wgpu::Face::Back);
        let building_pipeline = pipeline(
            "pick buildings",
            "vs_pick_building",
            back,
            building_layout.clone(),
        );
        // A ghost picks over its whole plot, not only its drawn edges.
        let ghost_pipeline = pipeline("pick ghosts", "vs_pick_building", None, building_layout);
        let block_pipeline = pipeline("pick blocks", "vs_pick_block", back, block_layout);

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick globals"),
            size: size_of::<PickGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let draw_stride = (size_of::<DrawUniform>() as u64).next_multiple_of(align.max(1));
        let draw_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick per-draw uniforms"),
            size: draw_stride * u64::from(PICK_MAX_DRAWS),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let draw_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pick per-draw uniforms"),
            layout: &draw_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &draw_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
                }),
            }],
        });

        let one = wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        };
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pick id"),
            size: one,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PICK_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pick depth"),
            size: one,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());

        let mesh = Meshes::build();
        let mesh_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("pick shape vertices"),
            contents: bytemuck::cast_slice(&mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mesh_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("pick shape indices"),
            contents: bytemuck::cast_slice(&mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let slots = (0..PICK_SLOTS)
            .map(|_| Slot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("pick read-back"),
                    size: PIXEL_BYTES,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                state: Arc::new(Mutex::new(SlotState::Free)),
                token: 0,
                mode: PickMode::Click,
                seq: 0,
            })
            .collect();

        Self {
            building_pipeline,
            ghost_pipeline,
            block_pipeline,
            globals_buffer,
            globals_layout,
            draw_buffer,
            draw_bind_group,
            draw_stride,
            color,
            color_view,
            depth_view,
            mesh_vertices,
            mesh_indices,
            shape_ranges: mesh.shape_ranges(),
            box_range: mesh.range(MeshKind::Box),
            slots,
            clicks: VecDeque::new(),
            hover: None,
            ready: Vec::new(),
            next_seq: 0,
            picks_since_frame: 0,
            max_draws_since_frame: 0,
        }
    }

    fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(|s| s.state() == SlotState::Free)
    }

    /// Requests waiting for a slot or in flight, and results not taken.
    fn pending(&self) -> bool {
        !self.ready.is_empty()
            || !self.clicks.is_empty()
            || self.hover.is_some()
            || self
                .slots
                .iter()
                .any(|s| matches!(s.state(), SlotState::Pending | SlotState::Mapped))
    }
}

impl Renderer {
    /// Asks what lies under pixel `px` (physical pixels of the target,
    /// origin top left, y down; never logical pixels, decision 0002) as
    /// drawn through `camera` from `batches`, the batches that cover the
    /// pixel (at most [`PICK_MAX_DRAWS`] are drawn; [`crate::MapRenderer`]
    /// chooses them by the ray through the pixel). The answer arrives
    /// through [`Renderer::take_picks`] with `token`, usually one or two
    /// polls later. Never waits for the GPU.
    ///
    /// With every read-back slot busy the request waits: a click in order,
    /// a hover replacing any hover already waiting ([`PickMode`]). The lens
    /// blend and floors factor are those of the renderer when the pick is
    /// drawn. A pixel outside the camera's viewport answers nothing.
    pub fn request_pick(
        &mut self,
        camera: &MapCamera,
        px: (u32, u32),
        token: u64,
        mode: PickMode,
        batches: &[BuildingBatch],
    ) {
        let pass = self.pick.get_or_insert_with(|| PickPass::new(&self.device));
        let seq = pass.next_seq;
        pass.next_seq += 1;
        if f64::from(px.0) >= camera.viewport.x || f64::from(px.1) >= camera.viewport.y {
            pass.ready.push((seq, mode, token, RawPick::default()));
            return;
        }
        let job = Job {
            lens_blend: self.lens_blend,
            floors_factor: self.floors_factor,
            flat: self.flat,
            camera: *camera,
            px,
            token,
            mode,
            seq,
            batches: batches
                .iter()
                .take(PICK_MAX_DRAWS as usize)
                .cloned()
                .collect(),
        };
        let queue_empty = pass.clicks.is_empty() && pass.hover.is_none();
        match (queue_empty, pass.free_slot()) {
            (true, Some(slot)) => self.encode_pick(slot, &job),
            _ => match mode {
                PickMode::Click => pass.clicks.push_back(job),
                PickMode::Hover => pass.hover = Some(job),
            },
        }
    }

    /// Pick results read back since the last call, as `(token, result)` in
    /// request order, without waiting: polls the device once
    /// (`PollType::Poll`), takes every mapped slot, then draws waiting
    /// requests into the freed slots. Of several hover results only the
    /// newest is returned. Call it once per loop turn while
    /// [`Renderer::picks_pending`] is true, also when no frame is drawn.
    pub fn take_picks(&mut self) -> Vec<(u64, RawPick)> {
        let Some(pass) = self.pick.as_mut() else {
            return Vec::new();
        };
        let _ = self.device.poll(wgpu::PollType::Poll);
        let mut out: Vec<(u64, PickMode, u64, RawPick)> = std::mem::take(&mut pass.ready);
        for slot in &pass.slots {
            match slot.state() {
                SlotState::Mapped => {
                    let texel = slot.buffer.get_mapped_range(..).ok().map(|m| {
                        let mut t = [0u32; 4];
                        for (v, c) in t.iter_mut().zip(m.as_chunks::<4>().0) {
                            *v = u32::from_le_bytes(*c);
                        }
                        t
                    });
                    slot.buffer.unmap();
                    slot.set(SlotState::Free);
                    let pick = texel.map_or(RawPick::default(), RawPick::from_texel);
                    out.push((slot.seq, slot.mode, slot.token, pick));
                }
                SlotState::Failed => {
                    // The mapping failed (device lost): answer nothing and
                    // reuse the slot; a lost device fails the next one too.
                    slot.set(SlotState::Free);
                    out.push((slot.seq, slot.mode, slot.token, RawPick::default()));
                }
                SlotState::Free | SlotState::Pending => {}
            }
        }
        self.pump_picks();
        coalesce(out)
    }

    /// Whether a pick waits for a slot, is in flight or has a result not
    /// taken yet. While true the loop keeps calling
    /// [`Renderer::take_picks`]; it is activity for the idle rule, though
    /// it needs no visible frame.
    #[must_use]
    pub fn picks_pending(&self) -> bool {
        self.pick.as_ref().is_some_and(PickPass::pending)
    }

    /// Picks drawn since the last frame took the count, and the most draws
    /// one of them took ([`FrameStats::picks`](crate::FrameStats),
    /// [`FrameStats::pick_draw_calls`](crate::FrameStats)).
    pub(in crate::renderer) fn take_pick_draws(&mut self) -> (u32, u32) {
        self.pick.as_mut().map_or((0, 0), |p| {
            (
                std::mem::take(&mut p.picks_since_frame),
                std::mem::take(&mut p.max_draws_since_frame),
            )
        })
    }

    /// Drops the requests still waiting for a read-back slot and returns
    /// their tokens; requests already drawn are kept. For a caller whose
    /// buffers are about to change under them (a new scene version).
    pub fn drop_queued_picks(&mut self) -> Vec<u64> {
        let Some(pass) = self.pick.as_mut() else {
            return Vec::new();
        };
        let mut jobs: Vec<Job> = pass.clicks.drain(..).collect();
        jobs.extend(pass.hover.take());
        jobs.sort_by_key(|j| j.seq);
        jobs.into_iter().map(|j| j.token).collect()
    }

    /// Moves waiting requests into free slots: clicks first, then the hover.
    fn pump_picks(&mut self) {
        loop {
            let Some(pass) = self.pick.as_mut() else {
                return;
            };
            let Some(slot) = pass.free_slot() else {
                return;
            };
            let Some(job) = pass.clicks.pop_front().or_else(|| pass.hover.take()) else {
                return;
            };
            self.encode_pick(slot, &job);
        }
    }

    /// Draws `job` into the 1 x 1 target, copies the pixel to `slot` and
    /// starts mapping it.
    fn encode_pick(&mut self, slot: usize, job: &Job) {
        let floors_view = self.scene.floors_view();
        let Some(pass) = self.pick.as_mut() else {
            return;
        };
        let (view_proj, eye) = job.camera.view_proj_relative();
        let globals = PickGlobals {
            view_proj: (pick_matrix(job.px, job.camera.viewport) * view_proj).to_cols_array_2d(),
            params: [job.lens_blend, PLOT_INSET, job.floors_factor, job.flat],
            view_mode: [
                crate::renderer::passes::scene::lift_scale(&job.camera),
                0.0,
                0.0,
                0.0,
            ],
        };
        self.queue
            .write_buffer(&pass.globals_buffer, 0, bytemuck::bytes_of(&globals));
        let globals_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pick globals"),
            layout: &pass.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pass.globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(floors_view),
                },
            ],
        });

        let drawn: Vec<_> = job
            .batches
            .iter()
            .filter_map(|b| {
                let entry = lookup(&self.buffers, b.buffer)?;
                (b.instances.start < b.instances.end && b.instances.end <= entry.len)
                    .then_some((b, entry))
            })
            .collect();
        let stride = pass.draw_stride as usize;
        let mut scratch = vec![0u8; stride * PICK_MAX_DRAWS as usize];
        for (i, (b, entry)) in drawn.iter().enumerate() {
            let rel = camera_relative(b.origin, eye);
            let plate = entry.kind == BufferKind::Blocks(crate::BlockRole::Plate);
            let u = DrawUniform {
                offset: [rel.x, rel.y, rel.z, f32::from(u8::from(plate))],
            };
            scratch[i * stride..i * stride + size_of::<DrawUniform>()]
                .copy_from_slice(bytemuck::bytes_of(&u));
        }
        self.queue.write_buffer(&pass.draw_buffer, 0, &scratch);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pick"),
            });
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pick"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &pass.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &pass.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_bind_group(0, &globals_bind_group, &[]);
            rp.set_vertex_buffer(0, pass.mesh_vertices.slice(..));
            rp.set_index_buffer(pass.mesh_indices.slice(..), wgpu::IndexFormat::Uint16);
            for (i, (b, entry)) in drawn.iter().enumerate() {
                let (pipeline, range) = match entry.kind {
                    BufferKind::Blocks(_) => (&pass.block_pipeline, pass.box_range.clone()),
                    BufferKind::Buildings if b.shape == Shape::Ghost => (
                        &pass.ghost_pipeline,
                        pass.shape_ranges[b.shape.index()].clone(),
                    ),
                    BufferKind::Buildings => (
                        &pass.building_pipeline,
                        pass.shape_ranges[b.shape.index()].clone(),
                    ),
                };
                rp.set_pipeline(pipeline);
                rp.set_vertex_buffer(1, entry.buffer.slice(..));
                rp.set_bind_group(1, &pass.draw_bind_group, &[(i * stride) as u32]);
                rp.draw_indexed(range, 0, b.instances.clone());
            }
        }
        let s = &mut pass.slots[slot];
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &pass.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &s.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        pass.picks_since_frame += 1;
        pass.max_draws_since_frame = pass.max_draws_since_frame.max(drawn.len() as u32);
        s.token = job.token;
        s.mode = job.mode;
        s.seq = job.seq;
        s.set(SlotState::Pending);
        let state = s.state.clone();
        s.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            *state.lock().unwrap_or_else(|e| e.into_inner()) = match result {
                Ok(()) => SlotState::Mapped,
                Err(_) => SlotState::Failed,
            };
        });
    }
}

/// Results in request order, with every hover but the newest dropped.
fn coalesce(mut out: Vec<(u64, PickMode, u64, RawPick)>) -> Vec<(u64, RawPick)> {
    out.sort_by_key(|r| r.0);
    let newest_hover = out
        .iter()
        .filter(|r| r.1 == PickMode::Hover)
        .map(|r| r.0)
        .max();
    out.into_iter()
        .filter(|r| r.1 == PickMode::Click || Some(r.0) == newest_hover)
        .map(|r| (r.2, r.3))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_matrix_puts_the_pixel_centre_at_the_origin() {
        let vp = DVec2::new(800.0, 600.0);
        for px in [(0, 0), (400, 300), (799, 599), (13, 577)] {
            let m = pick_matrix(px, vp);
            // Clip of the pixel centre, w = 2 to check the homogeneous form.
            let cx = 2.0 * (px.0 as f32 + 0.5) / 800.0 - 1.0;
            let cy = 1.0 - 2.0 * (px.1 as f32 + 0.5) / 600.0;
            let c = m * Vec4::new(cx * 2.0, cy * 2.0, 0.7, 2.0);
            assert!(c.x.abs() < 1e-3 && c.y.abs() < 1e-3, "{px:?} {c:?}");
            assert_eq!(c.z, 0.7);
            // The pixel's right edge lands on clip x = 1, its top on y = 1.
            let r = m * Vec4::new(cx + 1.0 / 800.0, cy + 1.0 / 600.0, 0.0, 1.0);
            assert!(
                (r.x - 1.0).abs() < 1e-3 && (r.y - 1.0).abs() < 1e-3,
                "{r:?}"
            );
        }
    }

    #[test]
    fn texel_floor_is_green_minus_one() {
        assert_eq!(
            RawPick::from_texel([0x1000_0003, 0, 9, 9]),
            RawPick {
                word: 0x1000_0003,
                floor: None
            }
        );
        assert_eq!(RawPick::from_texel([5, 3, 0, 0]).floor, Some(2));
    }

    #[test]
    fn coalescing_keeps_every_click_and_the_newest_hover() {
        let p = |w| RawPick {
            word: w,
            floor: None,
        };
        let out = coalesce(vec![
            (4, PickMode::Hover, 40, p(4)),
            (1, PickMode::Click, 10, p(1)),
            (2, PickMode::Hover, 20, p(2)),
            (3, PickMode::Click, 30, p(3)),
        ]);
        assert_eq!(out, vec![(10, p(1)), (30, p(3)), (40, p(4))]);
        let out = coalesce(vec![(2, PickMode::Hover, 20, p(2))]);
        assert_eq!(out, vec![(20, p(2))]);
    }
}
