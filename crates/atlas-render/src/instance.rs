//! The per-instance records the renderer reads as vertex buffers.

use atlas_scene::Shape;
use bytemuck::{Pod, Zeroable};

/// Buildings are drawn inset from each edge of their plot by this fraction of
/// the plot side, which leaves the streets (SDD 4.3).
pub const PLOT_INSET: f32 = 0.12;

/// Bits of [`BuildingInstance::flags`].
pub mod building_flags {
    /// Bits 0 to 2: the [`Shape`](atlas_scene::Shape) as its index.
    pub const SHAPE_MASK: u32 = 0x7;
    /// Bit 3: draw the roof hatched (test towers, SDD 4.1).
    pub const HATCHED_ROOF: u32 = 1 << 3;
    /// Bits 8 to 15: badges and the updating pulse
    /// ([`atlas_scene::BuildingFlags`] in its low eight bits). Reserved: the
    /// shader does not read them yet (badges are drawn by the label pass,
    /// #111).
    pub const BADGE_SHIFT: u32 = 8;
    pub const BADGE_MASK: u32 = 0xFF << BADGE_SHIFT;
}

/// One building, 40 bytes, read by the vertex shader as a per-instance vertex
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
/// Colours are packed sRGB with [`pack_rgba`]. `flags` holds the shape, the
/// hatched roof bit and the badge bits ([`building_flags`], built with
/// [`BuildingInstance::flags_for`]). The mesh is chosen per batch
/// ([`BuildingBatch::shape`](crate::BuildingBatch::shape)), not from these
/// bits. `strip` is the building's floor strip reference
/// (`offset << 8 | count`, `atlas_scene::floors`; 0 for a plain facade),
/// which the fragment shader reads facade floors from (#107), and `id`
/// its pick id (#109, not read by the shader yet). Pick id 0
/// means "nothing": callers store a file index plus one. The pick id is an
/// explicit field because WebGL2 emulates a non-zero first instance, so
/// `instance_index` is not reliable there.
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
    pub strip: u32,
    pub id: u32,
}

impl BuildingInstance {
    /// The `flags` word for a building of `shape` with `badges` (the low
    /// eight bits of [`atlas_scene::BuildingFlags`]). Test towers get the
    /// hatched roof bit.
    #[must_use]
    pub const fn flags_for(shape: Shape, badges: u8) -> u32 {
        let mut f = shape as u32 & building_flags::SHAPE_MASK;
        if matches!(shape, Shape::TestTower) {
            f |= building_flags::HATCHED_ROOF;
        }
        f | (badges as u32) << building_flags::BADGE_SHIFT
    }

    /// The shape stored in `flags`, if the bits name one.
    #[must_use]
    pub const fn shape(&self) -> Option<Shape> {
        Shape::from_u8((self.flags & building_flags::SHAPE_MASK) as u8)
    }
}

/// A rectangular block: a merged block of buildings (SDD 18.5) or a district
/// or module plate. 36 bytes, read as a per-instance vertex buffer.
///
/// `local_xy` is the south-west corner relative to the batch origin and
/// `size` the east-west and north-south extent, in cells. Unlike a building
/// it is drawn exactly as given, with no inset. Two sets of height and colour
/// blend like [`BuildingInstance`]. `id` is the pick id (#109), not read by
/// the shader yet.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct BlockInstance {
    pub local_xy: [f32; 2],
    pub size: [f32; 2],
    pub height_a: f32,
    pub height_b: f32,
    pub color_a: u32,
    pub color_b: u32,
    pub id: u32,
}

/// What an uploaded block buffer holds, which decides how it is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockRole {
    /// Merged blocks standing in for buildings: they count as building
    /// instances (decision 0004).
    Merged,
    /// District or module plates on the ground: they count only as draw
    /// calls (decision 0004), in [`FrameStats::plate_instances`](crate::FrameStats).
    Plate,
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
    use std::mem::offset_of;

    #[test]
    fn instance_is_40_bytes() {
        assert_eq!(size_of::<BuildingInstance>(), 40);
        assert_eq!(align_of::<BuildingInstance>(), 4);
    }

    #[test]
    fn field_offsets_match_shader_layout() {
        assert_eq!(offset_of!(BuildingInstance, local_xy), 0);
        assert_eq!(offset_of!(BuildingInstance, footprint), 8);
        assert_eq!(offset_of!(BuildingInstance, height_a), 12);
        assert_eq!(offset_of!(BuildingInstance, height_b), 16);
        assert_eq!(offset_of!(BuildingInstance, color_a), 20);
        assert_eq!(offset_of!(BuildingInstance, color_b), 24);
        assert_eq!(offset_of!(BuildingInstance, flags), 28);
        assert_eq!(offset_of!(BuildingInstance, strip), 32);
        assert_eq!(offset_of!(BuildingInstance, id), 36);
    }

    #[test]
    fn block_layout_matches_shader() {
        assert_eq!(size_of::<BlockInstance>(), 36);
        assert_eq!(align_of::<BlockInstance>(), 4);
        assert_eq!(offset_of!(BlockInstance, local_xy), 0);
        assert_eq!(offset_of!(BlockInstance, size), 8);
        assert_eq!(offset_of!(BlockInstance, height_a), 16);
        assert_eq!(offset_of!(BlockInstance, height_b), 20);
        assert_eq!(offset_of!(BlockInstance, color_a), 24);
        assert_eq!(offset_of!(BlockInstance, color_b), 28);
        assert_eq!(offset_of!(BlockInstance, id), 32);
    }

    #[test]
    fn flags_carry_shape_hatch_and_badges() {
        for shape in Shape::ALL {
            let f = BuildingInstance::flags_for(shape, 0xA5);
            let b = BuildingInstance {
                flags: f,
                ..BuildingInstance::default()
            };
            assert_eq!(b.shape(), Some(shape));
            assert_eq!(
                f & building_flags::HATCHED_ROOF != 0,
                shape == Shape::TestTower,
                "{shape:?}"
            );
            assert_eq!(
                (f & building_flags::BADGE_MASK) >> building_flags::BADGE_SHIFT,
                0xA5
            );
            // Nothing above bit 15 is used yet.
            assert_eq!(f >> 16, 0);
        }
        let bad = BuildingInstance {
            flags: 7,
            ..BuildingInstance::default()
        };
        assert_eq!(bad.shape(), None);
    }

    #[test]
    fn pack_rgba_puts_red_in_lowest_byte() {
        assert_eq!(pack_rgba(0x11, 0x22, 0x33, 0x44), 0x4433_2211);
    }
}
