//! The zoom level a camera pose would put in force, asked of the Renderer
//! epic's level function (SDD 4.2, #100): `atlas_scene::probe` over the
//! tile cut `atlas_scene::select` makes for that view, and `next_level`
//! applied until it settles, no coarser than the project's opening level.
//!
//! The scene data comes from the scene worker's snapshots, which the main
//! thread receives whether or not a renderer runs (`--no-map`). Heights are
//! each building record's own; the renderer's lens-slot heights stay in its
//! GPU-side copy.

use std::sync::Arc;

use atlas_render::MapCamera;
use atlas_scene::{Caps, LodParams, SceneData, Shape, ZoomLevel, ZoomProbe, next_level, probe};

/// The API's name for a scene zoom level.
#[must_use]
pub fn to_api(level: ZoomLevel) -> atlas_api::ZoomLevel {
    match level {
        ZoomLevel::Systems => atlas_api::ZoomLevel::Systems,
        ZoomLevel::Modules => atlas_api::ZoomLevel::Modules,
        ZoomLevel::Files => atlas_api::ZoomLevel::Files,
        ZoomLevel::Symbols => atlas_api::ZoomLevel::Symbols,
        ZoomLevel::Code => atlas_api::ZoomLevel::Code,
    }
}

/// The API levels a project with this opening level has: it and the finer
/// ones, coarse to fine (SDD 4.2).
#[must_use]
pub fn levels_from(floor: ZoomLevel) -> Vec<atlas_api::ZoomLevel> {
    atlas_api::RepoInfo::all_levels()
        .into_iter()
        .filter(|&l| from_api(l) >= floor)
        .collect()
}

/// The scene's name for an API zoom level.
#[must_use]
pub fn from_api(level: atlas_api::ZoomLevel) -> ZoomLevel {
    match level {
        atlas_api::ZoomLevel::Systems => ZoomLevel::Systems,
        atlas_api::ZoomLevel::Modules => ZoomLevel::Modules,
        atlas_api::ZoomLevel::Files => ZoomLevel::Files,
        atlas_api::ZoomLevel::Symbols => ZoomLevel::Symbols,
        atlas_api::ZoomLevel::Code => ZoomLevel::Code,
    }
}

/// [`next_level`] applied from `start` until it settles, never coarser
/// than `floor`.
#[must_use]
pub fn settle(start: ZoomLevel, probe: &ZoomProbe, floor: ZoomLevel) -> ZoomLevel {
    let mut z = start.max(floor);
    for _ in 0..ZoomLevel::ALL.len() {
        let n = next_level(z, probe).max(floor);
        if n == z {
            break;
        }
        z = n;
    }
    z
}

/// The level function over one scene.
#[derive(Clone)]
pub struct Levels {
    pub data: Arc<SceneData>,
    /// The project's opening level (SDD 4.2 "Small projects skip levels").
    pub floor: ZoomLevel,
}

impl Levels {
    /// Measures the view of `camera` as the map does.
    #[must_use]
    pub fn probe(&self, camera: &MapCamera) -> ZoomProbe {
        let data = &*self.data;
        let view = atlas_render::view_of(camera);
        let sel = atlas_scene::select(data, &view, Caps::default(), &LodParams::default(), None);
        let height = |chunk: u32, shape: Shape, i: u32| {
            data.chunk_index(chunk)
                .and_then(|c| data.buildings(c as u32, shape).get(i as usize))
                .map_or(0.0, |r| r.height)
        };
        probe(data, &view, &sel, height)
    }

    /// The level in force at `camera` arriving from coarser and from finer
    /// levels: with the 10% hysteresis the two can differ near a boundary.
    #[must_use]
    pub fn both_ways(&self, camera: &MapCamera) -> (ZoomLevel, ZoomLevel) {
        let p = self.probe(camera);
        (
            settle(self.floor, &p, self.floor),
            settle(ZoomLevel::Code, &p, self.floor),
        )
    }

    /// The level in force at `camera` from a cold start.
    #[must_use]
    pub fn at(&self, camera: &MapCamera) -> ZoomLevel {
        self.both_ways(camera).0
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! The scene of the navigation fixture city, with heights 4 to 24.
    use super::*;
    use crate::nav::world::fixture as wf;
    use atlas_layout::City;
    use atlas_scene::{SceneInput, synthetic_input, synthetic_unit_count};

    pub fn city(height: impl Fn(usize) -> f32) -> City {
        let mut city = City::from(&wf::layout());
        for (i, b) in city.buildings.iter_mut().enumerate() {
            b.height = height(i);
        }
        city
    }

    pub fn levels() -> Levels {
        levels_with(|i| 3.0 + (i % 3) as f32 * 2.0)
    }

    pub fn levels_with(height: impl Fn(usize) -> f32) -> Levels {
        let city = city(height);
        // Towers only: tiles and slabs are flat whatever their height.
        let mut files = synthetic_input(&city, 7);
        for f in &mut files {
            f.shape = Shape::Tower;
        }
        let data = SceneData::build(
            &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
            64,
        );
        Levels {
            data: Arc::new(data),
            floor: ZoomLevel::Systems,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_names_round_trip() {
        for l in ZoomLevel::ALL {
            assert_eq!(from_api(to_api(l)), l);
        }
    }

    #[test]
    fn far_is_systems_and_near_is_finer() {
        let levels = fixture::levels();
        let mut cam = MapCamera {
            tilt: 0.0,
            ..MapCamera::default()
        };
        cam.set_viewport(1600, 1000);
        cam.fit(glam::DVec2::new(0.0, -240.0), glam::DVec2::new(400.0, 0.0));
        cam.distance *= 4.0;
        assert_eq!(levels.at(&cam), ZoomLevel::Systems);
        cam.distance = 10.0;
        cam.target = glam::DVec2::new(11.0, -11.0);
        assert!(
            levels.at(&cam) >= ZoomLevel::Files,
            "{:?}",
            levels.probe(&cam)
        );
    }

    /// At distances across every level boundary, the two-sided check gives
    /// what the renderer's `ZoomState` settles on for the same view,
    /// arriving from Systems and from Code (no minimum stay: a still
    /// camera).
    #[test]
    fn both_ways_matches_zoom_state_at_every_boundary() {
        use atlas_scene::ZoomState;
        let levels = fixture::levels();
        let mut cam = MapCamera::default();
        cam.set_viewport(1600, 1000);
        cam.target = glam::DVec2::new(147.0, -147.0);
        let mut seen = std::collections::BTreeSet::new();
        let mut d = 2000.0;
        while d > 0.5 {
            cam.distance = d;
            let p = levels.probe(&cam);
            let mut from_top = ZoomState::new(ZoomLevel::Systems);
            // ZoomState moves at most one level per update without a stay:
            // update until it settles, as frames on a still camera do.
            let mut from_code = ZoomState::new(ZoomLevel::Systems);
            for _ in 0..5 {
                from_code.update(
                    &ZoomProbe {
                        centre_district_px: 1e12,
                        median_building_px: 1e12,
                        centre_building_px: 1e12,
                        centre_facade_px: 1e12,
                        ..p
                    },
                    0.0,
                    0.0,
                );
            }
            assert_eq!(from_code.level(), ZoomLevel::Code);
            let up = from_top.update(&p, 0.0, 0.0);
            let down = from_code.update(&p, 0.0, 0.0);
            assert_eq!(levels.both_ways(&cam), (up, down), "d = {d}: {p:?}");
            seen.insert(up);
            d *= 0.93;
        }
        assert_eq!(seen.len(), 5, "every level crossed: {seen:?}");
    }

    #[test]
    fn settle_respects_the_floor() {
        let p = ZoomProbe {
            view_short_px: 1000.0,
            view_h_px: 1000.0,
            ..ZoomProbe::default()
        };
        assert_eq!(
            settle(ZoomLevel::Code, &p, ZoomLevel::Files),
            ZoomLevel::Files
        );
        assert_eq!(
            settle(ZoomLevel::Systems, &p, ZoomLevel::Systems),
            ZoomLevel::Systems
        );
    }
}
