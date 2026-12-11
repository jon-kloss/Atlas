//! The camera path as map cameras, built exactly as the native frame
//! benchmark builds them (`atlas-bench` `frame::cameras`).

use atlas_render::MapCamera;
use atlas_scene::{path_hash, pose, poses};
use glam::DVec2;

/// The camera for frame `index` of `frames` over a city of `extent`, on a
/// surface of `size` physical pixels.
#[must_use]
pub fn camera(extent: (u32, u32), size: (u32, u32), index: u32, frames: u32) -> MapCamera {
    let p = pose(extent, index, frames);
    let mut c = MapCamera {
        target: DVec2::from_array(p.target),
        distance: p.distance,
        heading: p.heading,
        tilt: p.tilt,
        ..MapCamera::default()
    };
    c.set_viewport(size.0, size.1);
    c
}

/// The path hash of a run, as the native benchmark reports it.
#[must_use]
pub fn hash(extent: (u32, u32), frames: u32) -> u64 {
    path_hash(&poses(extent, frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cameras_follow_the_shared_path() {
        let c = camera((1000, 800), (640, 360), 17, 60);
        let p = pose((1000, 800), 17, 60);
        assert_eq!(c.target, DVec2::from_array(p.target));
        assert_eq!(c.distance, p.distance);
        assert_eq!(c.viewport, DVec2::new(640.0, 360.0));
    }

    #[test]
    fn hash_matches_the_pinned_gate_path() {
        // Same constant as atlas-scene's pinned test: the web build flies the
        // path of the native benchmark.
        assert_eq!(hash((4096, 4096), 3_600), 0x11d5_fe04_8ec3_6859);
    }
}
