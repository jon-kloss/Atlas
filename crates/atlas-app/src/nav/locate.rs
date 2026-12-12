//! "Where am I" in code terms (SDD 10, Breadcrumb): the unit, module and
//! file under the centre of the visible map.

use atlas_core::NodeId;
use atlas_render::MapCamera;

use super::target::centre_ground;
use super::world::{NavWorld, Slot};
use crate::layout::PxRect;

/// The nodes under the centre of the visible map, outermost first. The
/// unit is the district: a unit district has its unit's id (#87).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Located {
    pub unit: Option<NodeId>,
    pub module: Option<NodeId>,
    pub file: Option<NodeId>,
}

/// The nodes under the ground point at the centre of `view` (physical
/// pixels of the camera's surface). Nothing when the centre is above the
/// horizon or off the city.
#[must_use]
pub fn locate(camera: &MapCamera, view: PxRect, world: &NavWorld) -> Located {
    let Some(p) = centre_ground(camera, view) else {
        return Located::default();
    };
    let hit = world.at(p);
    Located {
        unit: hit.district.and_then(|d| world.node(Slot::District(d))),
        module: hit.module.and_then(|m| world.node(Slot::Module(m))),
        file: hit.file.and_then(|f| world.node(Slot::File(f))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::target::pose_for_rect;
    use crate::nav::world::{fixture::world, world_rect};

    #[test]
    fn names_what_is_under_the_centre_of_the_visible_area() {
        let w = world();
        let mut cam = MapCamera::default();
        cam.set_viewport(1600, 1000);
        // A panel covers the left 1000 px: the centre is that of the rest.
        let view = PxRect {
            x: 1000,
            y: 0,
            width: 600,
            height: 1000,
        };
        let slot = w.find(NodeId(170)).unwrap();
        let (min, max) = world_rect(w.rect(slot).unwrap());
        let cam = pose_for_rect(min, max, &cam, view).on(&cam);
        let got = locate(&cam, view, &w);
        assert_eq!(
            got,
            Located {
                unit: Some(NodeId(10)),
                module: Some(NodeId(21)),
                file: Some(NodeId(170)),
            }
        );
        // The window's own centre is elsewhere.
        assert_ne!(locate(&cam, PxRect::default(), &w), got);
    }

    #[test]
    fn nothing_above_the_horizon_or_off_the_city() {
        let w = world();
        let mut cam = MapCamera {
            target: glam::DVec2::new(-500.0, 500.0),
            ..MapCamera::default()
        };
        assert_eq!(locate(&cam, PxRect::default(), &w), Located::default());
        cam.target = glam::DVec2::new(5.0, -5.0);
        assert_eq!(locate(&cam, PxRect::default(), &w).unit, Some(NodeId(10)));
    }
}
