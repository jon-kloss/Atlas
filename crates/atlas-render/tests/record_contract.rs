//! The scene's record encoding (`atlas_scene::record`, #101) writes exactly
//! the bytes of the renderer's instance structs (#104), so scene diffs
//! upload without conversion.

use atlas_render::{BlockInstance, BuildingInstance};
use atlas_scene::record::{
    BLOCK_RECORD_BYTES, BUILDING_RECORD_BYTES, block, building, flags_word, put_block, put_building,
};
use atlas_scene::{BlockRecord, BuildingFlags, BuildingRecord, Shape};
use std::mem::offset_of;

#[test]
fn sizes_and_offsets_match() {
    assert_eq!(size_of::<BuildingInstance>(), BUILDING_RECORD_BYTES);
    assert_eq!(size_of::<BlockInstance>(), BLOCK_RECORD_BYTES);
    assert_eq!(offset_of!(BuildingInstance, local_xy), building::LOCAL_XY);
    assert_eq!(offset_of!(BuildingInstance, footprint), building::FOOTPRINT);
    assert_eq!(offset_of!(BuildingInstance, height_a), building::HEIGHT_A);
    assert_eq!(offset_of!(BuildingInstance, height_b), building::HEIGHT_B);
    assert_eq!(offset_of!(BuildingInstance, color_a), building::COLOR_A);
    assert_eq!(offset_of!(BuildingInstance, color_b), building::COLOR_B);
    assert_eq!(offset_of!(BuildingInstance, flags), building::FLAGS);
    assert_eq!(offset_of!(BuildingInstance, strip), building::STRIP);
    assert_eq!(offset_of!(BuildingInstance, id), building::ID);
    assert_eq!(offset_of!(BlockInstance, local_xy), block::LOCAL_XY);
    assert_eq!(offset_of!(BlockInstance, size), block::SIZE);
    assert_eq!(offset_of!(BlockInstance, height_a), block::HEIGHT_A);
    assert_eq!(offset_of!(BlockInstance, height_b), block::HEIGHT_B);
    assert_eq!(offset_of!(BlockInstance, color_a), block::COLOR_A);
    assert_eq!(offset_of!(BlockInstance, color_b), block::COLOR_B);
    assert_eq!(offset_of!(BlockInstance, id), block::ID);
}

#[test]
fn encoded_records_are_the_instance_bytes() {
    let badges = [
        BuildingFlags::EMPTY,
        BuildingFlags::PARSE_PROBLEM | BuildingFlags::UPDATING,
        BuildingFlags::STRUCTURE_ONLY | BuildingFlags::VERY_LARGE,
    ];
    for shape in Shape::ALL {
        for (k, flags) in badges.into_iter().enumerate() {
            let r = BuildingRecord {
                local_xy: [12.5 + k as f32, -3.25],
                footprint: 4.0,
                height: 9.0,
                color: 0x11_22_33_44,
                file: 1_000 + k as u32,
                flags: flags.0,
                shape: shape as u8,
            };
            let mut ours = Vec::new();
            put_building(
                &mut ours,
                &r,
                (2.5, 0xFF00_00FF),
                (7.75, 0xFF12_3456),
                r.flags,
                99,
            );
            let theirs = BuildingInstance {
                local_xy: r.local_xy,
                footprint: r.footprint,
                height_a: 2.5,
                height_b: 7.75,
                color_a: 0xFF00_00FF,
                color_b: 0xFF12_3456,
                flags: BuildingInstance::flags_for(shape, (r.flags & 0xFF) as u8),
                strip: 99,
                id: atlas_scene::pick::word(atlas_scene::PickKind::File, r.file),
            };
            assert_eq!(flags_word(shape as u8, r.flags), theirs.flags);
            assert_eq!(ours, bytemuck::bytes_of(&theirs), "{shape:?} {flags:?}");
        }
    }
    let r = BlockRecord {
        local_xy: [-1.0, 2.0],
        size: [30.0, 12.5],
        height: 3.0,
        color: 5,
        pick: atlas_scene::pick::word(atlas_scene::PickKind::District, 3),
    };
    let mut ours = Vec::new();
    put_block(&mut ours, &r, (1.5, 6), (2.5, 7));
    let theirs = BlockInstance {
        local_xy: r.local_xy,
        size: r.size,
        height_a: 1.5,
        height_b: 2.5,
        color_a: 6,
        color_b: 7,
        id: 0x3000_0003,
    };
    assert_eq!(ours, bytemuck::bytes_of(&theirs));
}
