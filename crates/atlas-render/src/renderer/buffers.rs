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

    /// Uploads building records given as bytes (the layout of
    /// [`BuildingInstance`], little-endian, as `atlas_scene::record` writes
    /// them) into a new GPU buffer. `None` when the length is not whole
    /// records.
    pub fn upload_building_bytes(&mut self, bytes: &[u8]) -> Option<BufferId> {
        let size = size_of::<BuildingInstance>();
        if !bytes.len().is_multiple_of(size) {
            return None;
        }
        let len = bytes.len() / size;
        let contents = if bytes.is_empty() {
            bytemuck::bytes_of(&ZERO_INSTANCE)
        } else {
            bytes
        };
        Some(self.upload(contents, len, BufferKind::Buildings))
    }

    /// Uploads block records given as bytes (the layout of
    /// [`BlockInstance`]) into a new GPU buffer drawn as `role`. `None`
    /// when the length is not whole records.
    pub fn upload_block_bytes(&mut self, bytes: &[u8], role: BlockRole) -> Option<BufferId> {
        let size = size_of::<BlockInstance>();
        if !bytes.len().is_multiple_of(size) {
            return None;
        }
        let len = bytes.len() / size;
        let contents = if bytes.is_empty() {
            bytemuck::bytes_of(&ZERO_INSTANCE)
        } else {
            bytes
        };
        Some(self.upload(contents, len, BufferKind::Blocks(role)))
    }

    /// Overwrites whole records from record `first` on in any uploaded
    /// instance buffer, from bytes in the buffer's record layout. Returns
    /// `false` (and writes nothing) if the buffer is unknown, the bytes are
    /// not whole records or the range does not fit.
    pub fn write_record_bytes(&mut self, id: BufferId, first: u32, bytes: &[u8]) -> bool {
        let Some(entry) = self.buffer(id) else {
            return false;
        };
        let size = match entry.kind {
            BufferKind::Buildings => size_of::<BuildingInstance>(),
            BufferKind::Blocks(_) => size_of::<BlockInstance>(),
        };
        if !bytes.len().is_multiple_of(size) {
            return false;
        }
        let end = u64::from(first) + (bytes.len() / size) as u64;
        if end > u64::from(entry.len) {
            return false;
        }
        if !bytes.is_empty() {
            // Records are 40 or 36 bytes: offset and length stay multiples
            // of wgpu's 4-byte copy alignment.
            self.queue
                .write_buffer(&entry.buffer, u64::from(first) * size as u64, bytes);
        }
        true
    }

    /// Records in an uploaded buffer, or `None` for an unknown id.
    #[must_use]
    pub fn instance_count(&self, id: BufferId) -> Option<u32> {
        self.buffer(id).map(|e| e.len)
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
