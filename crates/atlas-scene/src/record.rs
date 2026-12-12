//! The byte layout of the renderer's per-instance records (#104), written
//! here so scene diffs carry bytes the renderer uploads without conversion.
//!
//! Every field is a 4-byte little-endian value, so the records are the same
//! bytes as the renderer's `#[repr(C)]` `BuildingInstance` (40 bytes) and
//! `BlockInstance` (36 bytes) on every little-endian target, which covers
//! every GPU target Atlas builds for. `atlas-render`'s test
//! `record_contract` checks the two definitions byte for byte.

use crate::data::{BlockRecord, BuildingRecord};
use crate::input::Shape;

/// Size of one building record: `BuildingInstance`.
pub const BUILDING_RECORD_BYTES: usize = 40;
/// Size of one merged block or plate record: `BlockInstance`.
pub const BLOCK_RECORD_BYTES: usize = 36;
/// Size of one entry of a lens-set write: height (`f32`) then colour
/// (`u32`).
pub const LENS_ENTRY_BYTES: usize = 8;

/// Field offsets of a building record.
pub mod building {
    pub const LOCAL_XY: usize = 0;
    pub const FOOTPRINT: usize = 8;
    pub const HEIGHT_A: usize = 12;
    pub const HEIGHT_B: usize = 16;
    pub const COLOR_A: usize = 20;
    pub const COLOR_B: usize = 24;
    pub const FLAGS: usize = 28;
    pub const STRIP: usize = 32;
    pub const ID: usize = 36;
}

/// Field offsets of a block record.
pub mod block {
    pub const LOCAL_XY: usize = 0;
    pub const SIZE: usize = 8;
    pub const HEIGHT_A: usize = 16;
    pub const HEIGHT_B: usize = 20;
    pub const COLOR_A: usize = 24;
    pub const COLOR_B: usize = 28;
    pub const ID: usize = 32;
}

/// Bits 0 to 2 of a building's `flags` word: the shape index.
pub const SHAPE_MASK: u32 = 0x7;
/// Bit 3: hatched roof (test towers).
pub const HATCHED_ROOF: u32 = 1 << 3;
/// Bits 8 to 15: the low eight bits of [`crate::BuildingFlags`].
pub const BADGE_SHIFT: u32 = 8;

/// The renderer's `flags` word for a building of shape `shape` (as `u8`)
/// with the badge bits `badges` ([`crate::BuildingFlags`]; only the low
/// eight bits are carried). Same as `BuildingInstance::flags_for`.
#[must_use]
pub const fn flags_word(shape: u8, badges: u16) -> u32 {
    let mut f = shape as u32 & SHAPE_MASK;
    if shape == Shape::TestTower as u8 {
        f |= HATCHED_ROOF;
    }
    f | ((badges & 0xFF) as u32) << BADGE_SHIFT
}

fn put_f32(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Appends one building record. `a` and `b` are the height and colour of
/// the two lens slots, `flags` the [`crate::BuildingFlags`] bits to carry,
/// `strip` the floor strip reference (0 for none). The id is the pick word
/// ([`crate::pick`]) of the record's stable building id (#234).
pub fn put_building(
    out: &mut Vec<u8>,
    r: &BuildingRecord,
    a: (f32, u32),
    b: (f32, u32),
    flags: u16,
    strip: u32,
) {
    put_f32(out, r.local_xy[0]);
    put_f32(out, r.local_xy[1]);
    put_f32(out, r.footprint);
    put_f32(out, a.0);
    put_f32(out, b.0);
    put_u32(out, a.1);
    put_u32(out, b.1);
    put_u32(out, flags_word(r.shape, flags));
    put_u32(out, strip);
    put_u32(out, crate::pick::word(crate::pick::PickKind::File, r.id));
}

/// Appends one block record with the two lens slots `a` and `b`. The id is
/// the record's pick word ([`BlockRecord::pick`]).
pub fn put_block(out: &mut Vec<u8>, r: &BlockRecord, a: (f32, u32), b: (f32, u32)) {
    put_f32(out, r.local_xy[0]);
    put_f32(out, r.local_xy[1]);
    put_f32(out, r.size[0]);
    put_f32(out, r.size[1]);
    put_f32(out, a.0);
    put_f32(out, b.0);
    put_u32(out, a.1);
    put_u32(out, b.1);
    put_u32(out, r.pick);
}

/// FNV-1a, 64 bits, over `bytes`: how the worker tells whether an array
/// changed without keeping a copy of what it sent.
#[must_use]
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn building_record_fields_land_at_their_offsets() {
        let r = BuildingRecord {
            local_xy: [1.5, -2.0],
            footprint: 3.0,
            height: 9.0,
            color: 7,
            id: 41,
            flags: 0x1_09,
            shape: Shape::TestTower as u8,
        };
        let mut out = Vec::new();
        put_building(&mut out, &r, (4.0, 0xAABB), (5.0, 0xCCDD), r.flags, 77);
        assert_eq!(out.len(), BUILDING_RECORD_BYTES);
        let f = |o: usize| f32::from_le_bytes(out[o..o + 4].try_into().unwrap());
        let u = |o: usize| u32::from_le_bytes(out[o..o + 4].try_into().unwrap());
        assert_eq!(f(building::LOCAL_XY), 1.5);
        assert_eq!(f(building::LOCAL_XY + 4), -2.0);
        assert_eq!(f(building::FOOTPRINT), 3.0);
        assert_eq!(f(building::HEIGHT_A), 4.0);
        assert_eq!(f(building::HEIGHT_B), 5.0);
        assert_eq!(u(building::COLOR_A), 0xAABB);
        assert_eq!(u(building::COLOR_B), 0xCCDD);
        // Shape 1, hatched, badges 0x09 (bit 8 of the flags is dropped).
        assert_eq!(u(building::FLAGS), 1 | HATCHED_ROOF | 0x09 << BADGE_SHIFT);
        assert_eq!(u(building::STRIP), 77);
        assert_eq!(u(building::ID), 1 << 28 | 41);
    }

    #[test]
    fn block_record_fields_land_at_their_offsets() {
        let r = BlockRecord {
            local_xy: [1.0, 2.0],
            size: [3.0, 4.0],
            height: 0.0,
            color: 0,
            pick: 0x2000_0005,
        };
        let mut out = Vec::new();
        put_block(&mut out, &r, (5.0, 6), (7.0, 8));
        assert_eq!(out.len(), BLOCK_RECORD_BYTES);
        let f = |o: usize| f32::from_le_bytes(out[o..o + 4].try_into().unwrap());
        let u = |o: usize| u32::from_le_bytes(out[o..o + 4].try_into().unwrap());
        assert_eq!(f(block::SIZE + 4), 4.0);
        assert_eq!(f(block::HEIGHT_A), 5.0);
        assert_eq!(f(block::HEIGHT_B), 7.0);
        assert_eq!(u(block::COLOR_A), 6);
        assert_eq!(u(block::COLOR_B), 8);
        assert_eq!(u(block::ID), 0x2000_0005);
    }

    #[test]
    fn fnv1a_matches_reference_values() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
