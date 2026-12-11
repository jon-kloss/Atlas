//! The city the shell shows: the seeded synthetic city from `atlas-layout`
//! (#5), turned into renderer instances with one batch per district.

use std::ops::Range;

use atlas_layout::{Bucket, SyntheticCity, SyntheticParams, generate};
use atlas_render::{BuildingInstance, Shape, pack_rgba};
use glam::{DVec2, DVec3};

/// Buildings in the shell's demo city: enough to look like a city, small
/// enough to generate in a moment at start-up.
pub const DEMO_BUILDINGS: u32 = 20_000;

/// Okabe-Ito district colours (SDD 4.4).
const DISTRICT_COLOURS: [(u8, u8, u8); 8] = [
    (0xE6, 0x9F, 0x00),
    (0x56, 0xB4, 0xE9),
    (0x00, 0x9E, 0x73),
    (0xF0, 0xE4, 0x42),
    (0x00, 0x72, 0xB2),
    (0xD5, 0x5E, 0x00),
    (0xCC, 0x79, 0xA7),
    (0x9A, 0xA3, 0xB2),
];

/// Instances and per-district batches, ready to upload.
#[derive(Clone, Debug)]
pub struct Scene {
    pub instances: Vec<BuildingInstance>,
    /// (world origin, instance range) per district.
    pub batches: Vec<(DVec3, Range<u32>)>,
    /// Ground bounds in world cells (x east, y north).
    pub min: DVec2,
    pub max: DVec2,
}

/// The demo city: [`DEMO_BUILDINGS`] buildings from the default synthetic
/// parameters. The same on every run.
#[must_use]
pub fn demo_scene() -> Scene {
    let params = SyntheticParams {
        buildings: DEMO_BUILDINGS,
        ..SyntheticParams::default()
    };
    scene_from_city(&generate(&params))
}

/// Converts layout cells (rows grow south) into renderer world cells (y
/// grows north) and groups buildings by district.
#[must_use]
pub fn scene_from_city(city: &SyntheticCity) -> Scene {
    let height = f64::from(city.extent.1);
    let mut instances = Vec::with_capacity(city.buildings.len());
    let mut batches = Vec::with_capacity(city.districts.len());
    for (d, district) in city.districts.iter().enumerate() {
        let rect = district.rect;
        // South-west corner of the district in world cells.
        let origin = DVec3::new(
            f64::from(rect.col),
            height - f64::from(rect.row) - f64::from(rect.h),
            0.0,
        );
        let (r, g, b) = DISTRICT_COLOURS[d % DISTRICT_COLOURS.len()];
        let colour = pack_rgba(r, g, b, 255);
        let start = instances.len() as u32;
        let modules =
            district.first_child as usize..(district.first_child + district.child_count) as usize;
        for module in &city.modules[modules] {
            let files =
                module.first_child as usize..(module.first_child + module.child_count) as usize;
            for building in &city.buildings[files] {
                let side = Bucket(building.bucket).side();
                let world_x = f64::from(building.col);
                let world_y = height - f64::from(building.row) - f64::from(side);
                instances.push(BuildingInstance {
                    local_xy: [(world_x - origin.x) as f32, (world_y - origin.y) as f32],
                    footprint: side as f32,
                    height_a: building.height,
                    height_b: building.height,
                    color_a: colour,
                    color_b: colour,
                    // The demo city is all towers.
                    flags: BuildingInstance::flags_for(Shape::Tower, 0),
                    strip: 0,
                    id: instances.len() as u32 + 1,
                });
            }
        }
        let end = instances.len() as u32;
        if end > start {
            batches.push((origin, start..end));
        }
    }
    Scene {
        instances,
        batches,
        min: DVec2::ZERO,
        max: DVec2::new(f64::from(city.extent.0), height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_scene_has_every_building_once() {
        let s = demo_scene();
        assert_eq!(s.instances.len(), DEMO_BUILDINGS as usize);
        let covered: u32 = s.batches.iter().map(|(_, r)| r.end - r.start).sum();
        assert_eq!(covered, DEMO_BUILDINGS);
        // Batches are contiguous and in order.
        let mut next = 0;
        for (_, r) in &s.batches {
            assert_eq!(r.start, next);
            next = r.end;
        }
    }

    #[test]
    fn buildings_lie_inside_the_city() {
        let s = demo_scene();
        for (origin, range) in &s.batches {
            for i in &s.instances[range.start as usize..range.end as usize] {
                let x = origin.x + f64::from(i.local_xy[0]);
                let y = origin.y + f64::from(i.local_xy[1]);
                let f = f64::from(i.footprint);
                assert!(x >= s.min.x && y >= s.min.y, "{x} {y}");
                assert!(x + f <= s.max.x && y + f <= s.max.y, "{x} {y} {f}");
                assert!((1.0..=8.0).contains(&i.footprint));
                assert!(i.height_a >= 1.0 && i.height_a <= 40.0);
            }
        }
    }

    #[test]
    fn demo_scene_is_deterministic() {
        let a = demo_scene();
        let b = demo_scene();
        assert_eq!(a.instances, b.instances);
        assert_eq!(a.batches, b.batches);
    }
}
