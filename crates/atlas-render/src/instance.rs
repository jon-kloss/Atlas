//! The per-building instance record.

use bytemuck::{Pod, Zeroable};

/// Buildings are drawn inset from each edge of their plot by this fraction of
/// the plot side, which leaves the streets (SDD 4.3).
pub const PLOT_INSET: f32 = 0.12;

/// One building, 32 bytes, read by the vertex shader as a per-instance vertex
/// buffer.
///
/// Positions are in city cells relative to the origin of the
/// [`BuildingBatch`](crate::BuildingBatch) the instance is drawn in, so they
/// stay small enough for 32-bit floats. `local_xy` is the plot corner with the
/// smallest x and y (south-west, x east and y north); `footprint` is the plot
/// side in cells. The building is drawn
/// inset by [`PLOT_INSET`] of the side on every edge.
///
/// Each instance carries two sets of height and colour. The renderer's lens
/// blend factor mixes set `a` (0.0) and set `b` (1.0) on the GPU, so a lens
/// switch writes the new set once and animates without touching the CPU
/// (SDD 18.5).
///
/// Colours are packed sRGB with [`pack_rgba`]. `flags` is reserved for later
/// stories and ignored by the shader today.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct BuildingInstance {
    pub local_xy: [f32; 2],
    pub footprint: f32,
    pub height_a: f32,
    pub height_b: f32,
    pub color_a: u32,
    pub color_b: u32,
    pub flags: u32,
}

/// Packs 8-bit sRGB colour channels into the `u32` layout the shader unpacks
/// with `unpack4x8unorm` (red in the lowest byte).
#[must_use]
pub const fn pack_rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_is_32_bytes() {
        assert_eq!(std::mem::size_of::<BuildingInstance>(), 32);
        assert_eq!(std::mem::align_of::<BuildingInstance>(), 4);
    }

    #[test]
    fn field_offsets_match_shader_layout() {
        assert_eq!(std::mem::offset_of!(BuildingInstance, local_xy), 0);
        assert_eq!(std::mem::offset_of!(BuildingInstance, footprint), 8);
        assert_eq!(std::mem::offset_of!(BuildingInstance, height_a), 12);
        assert_eq!(std::mem::offset_of!(BuildingInstance, height_b), 16);
        assert_eq!(std::mem::offset_of!(BuildingInstance, color_a), 20);
        assert_eq!(std::mem::offset_of!(BuildingInstance, color_b), 24);
        assert_eq!(std::mem::offset_of!(BuildingInstance, flags), 28);
    }

    #[test]
    fn pack_rgba_puts_red_in_lowest_byte() {
        assert_eq!(pack_rgba(0x11, 0x22, 0x33, 0x44), 0x4433_2211);
    }
}
