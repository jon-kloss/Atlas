//! Instance buffers: upload, overwrite, free, and the [`BufferId`] handles
//! batches name them by.

use wgpu::util::DeviceExt;

use super::Renderer;
use crate::instance::{BlockInstance, BlockRole, BuildingInstance};

/// Handle to an instance buffer uploaded with [`Renderer::upload_instances`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferId {
    slot: u32,
    generation: u32,
}

/// What an uploaded buffer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BufferKind {
    Buildings,
    Blocks(BlockRole),
}

pub(super) struct InstanceBuffer {
    pub(super) buffer: wgpu::Buffer,
    pub(super) len: u32,
    generation: u32,
    pub(super) kind: BufferKind,
}

const ZERO_INSTANCE: BuildingInstance = BuildingInstance {
    local_xy: [0.0; 2],
    footprint: 0.0,
    height_a: 0.0,
    height_b: 0.0,
    color_a: 0,
    color_b: 0,
    flags: 0,
    strip: 0,
    id: 0,
};

impl Renderer {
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
}

pub(super) fn lookup(buffers: &[Option<InstanceBuffer>], id: BufferId) -> Option<&InstanceBuffer> {
    buffers
        .get(id.slot as usize)?
        .as_ref()
        .filter(|e| e.generation == id.generation)
}
