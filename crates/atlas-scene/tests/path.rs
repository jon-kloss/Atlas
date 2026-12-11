//! The scripted gate path over the 1,000,000-building city: caps hold, and
//! the peak draw calls and the detail drawn are printed for the report.

mod common;

use atlas_scene::{Caps, DEFAULT_FRAMES, LodParams, Selection, poses, select};
use common::{Cam, million};
use glam::DVec2;

#[test]
fn scripted_path_stays_within_caps() {
    let city = million();
    let scene = &city.scene;
    let caps = Caps::default();
    let lod = LodParams::default();
    let mut prev: Option<Selection> = None;
    let (mut max_i, mut max_d, mut sum_b, mut sum_d) = (0, 0, 0u64, 0u64);
    let path = poses(city.extent, DEFAULT_FRAMES);
    for (i, p) in path.iter().enumerate() {
        let cam = Cam::new(DVec2::from(p.target), p.distance, p.heading, p.tilt);
        let s = select(scene, &cam.view(), caps, &lod, prev.as_ref());
        assert!(
            s.stats.instances <= caps.instances,
            "frame {i}: {:?}",
            s.stats
        );
        assert!(
            s.stats.draw_calls <= caps.draw_calls,
            "frame {i}: {:?}",
            s.stats
        );
        max_i = max_i.max(s.stats.instances);
        max_d = max_d.max(s.stats.draw_calls);
        sum_b += u64::from(s.stats.buildings);
        sum_d += u64::from(s.stats.draw_calls);
        prev = Some(s);
    }
    let n = path.len() as f64;
    let mean_buildings = sum_b as f64 / n;
    // M0 (one building array, before shapes) drew 815 buildings a frame on
    // average over this path with a peak of 115 draws. Per-shape draws must
    // not push detail down noticeably.
    assert!(mean_buildings >= 775.0, "detail fell: {mean_buildings:.0}");
    println!(
        "scripted path, {} frames: peak {max_i} instances, peak {max_d} draw calls, mean {:.1} draw calls, mean {:.0} buildings drawn",
        path.len(),
        sum_d as f64 / n,
        mean_buildings,
    );
}
