//! Where a navigation lands: [`pose_for_rect`] frames ground inside the
//! visible map area, [`pose_for_level`] frames the right thing for a zoom
//! level and then checks with the level function ([`Levels`]) that the
//! level is in force there, adjusting the distance until it is.
//!
//! The SDD gives the thresholds at which levels switch, not a framing for a
//! jump. Assumed (story #129): Systems frames the whole city; Modules the
//! district under the centre; Files the module under the centre; Symbols the
//! file under the centre, about 300 px wide; Code that file tilted so its
//! facade fills most of the view.

use atlas_layout::grid::Rect;
use atlas_render::{MapCamera, Projection};
use atlas_scene::ZoomLevel;
use glam::DVec2;

use super::level::Levels;
use super::pose::{MAX_DISTANCE, MAX_TILT, MIN_DISTANCE, Pose};
use super::world::{Hit, NavWorld, Slot, world_rect};
use crate::layout::PxRect;
use crate::native_input::frame_in_rect;

/// The width a file is framed at for the Symbols level, px: a quarter over
/// the 240 px at which Symbols starts (SDD 4.2), clear of the hysteresis.
pub const SYMBOLS_FILE_PX: f64 = 300.0;
/// The tilt the Code level is framed at in 3D: a facade only shows from the
/// side. 2D measures the drawn width instead (#100).
pub const CODE_TILT: f64 = 55.0 * std::f64::consts::PI / 180.0;
/// Most level-function evaluations one target may take.
pub const MAX_LEVEL_STEPS: usize = 16;

/// The pose that frames the ground rectangle `min..max` inside `view`, the
/// visible map area in physical pixels of the camera's surface, keeping
/// heading and tilt.
#[must_use]
pub fn pose_for_rect(min: DVec2, max: DVec2, camera: &MapCamera, view: PxRect) -> Pose {
    let mut c = *camera;
    let surface = (c.viewport.x as u32, c.viewport.y as u32);
    frame_in_rect(&mut c, min, max, surface, view);
    Pose::of(&c)
}

/// Physical pixels per cell at the target of `camera` with distance `d`.
fn px_per_cell(camera: &MapCamera, d: f64) -> f64 {
    camera.viewport.y.max(1.0) / (2.0 * d * (camera.fov_y * 0.5).tan())
}

/// The pose that puts the centre of `rect` at the centre of `view`, at
/// distance `distance`.
fn centred(rect: Rect, distance: f64, tilt: f64, camera: &MapCamera, view: PxRect) -> Pose {
    let (min, max) = world_rect(rect);
    let mut c = *camera;
    c.tilt = tilt.clamp(0.0, MAX_TILT);
    let mut p = pose_for_rect(min, max, &c, view);
    // `pose_for_rect` chose the target for its own distance: keep the
    // ground point that lands at the view's centre while changing it.
    let mut at = p.on(&c);
    let (cx, cy) = view_centre(&at, view);
    let before = at.ground_point(DVec2::new(cx, cy));
    at.distance = distance.clamp(MIN_DISTANCE, MAX_DISTANCE);
    if let (Some(b), Some(a)) = (before, at.ground_point(DVec2::new(cx, cy))) {
        at.target += b - a;
    }
    p = Pose::of(&at);
    p
}

/// The centre of the visible map area, or of the surface when it is empty.
#[must_use]
pub fn view_centre(camera: &MapCamera, view: PxRect) -> (f64, f64) {
    if view.is_empty() {
        (camera.viewport.x * 0.5, camera.viewport.y * 0.5)
    } else {
        view.centre()
    }
}

/// The ground point at the centre of the visible map area.
#[must_use]
pub fn centre_ground(camera: &MapCamera, view: PxRect) -> Option<DVec2> {
    let (cx, cy) = view_centre(camera, view);
    camera.ground_point(DVec2::new(cx, cy))
}

/// What a level frames, before the level check.
fn first_guess(
    level: ZoomLevel,
    world: &NavWorld,
    focus: &Focus,
    camera: &MapCamera,
    view: PxRect,
) -> Pose {
    let frame = |slot: Option<Slot>| {
        let r = slot
            .and_then(|s| world.rect(s))
            .unwrap_or_else(|| world.city_rect());
        let (min, max) = world_rect(r);
        pose_for_rect(min, max, camera, view)
    };
    let hit = &focus.hit;
    match level {
        ZoomLevel::Systems => frame(None),
        ZoomLevel::Modules => frame(hit.district.map(Slot::District)),
        ZoomLevel::Files => frame(
            hit.module
                .map(Slot::Module)
                .or(hit.district.map(Slot::District)),
        ),
        ZoomLevel::Symbols | ZoomLevel::Code => {
            let Some(file) = world.nearest_file(focus.point, hit) else {
                return frame(hit.module.map(Slot::Module));
            };
            let rect = world
                .rect(Slot::File(file))
                .expect("an index from the world");
            let drawn = f64::from(rect.w) * (1.0 - 2.0 * f64::from(atlas_scene::PLOT_INSET));
            // Distance at which the drawn width is SYMBOLS_FILE_PX.
            let d = drawn * px_per_cell(camera, 1.0) / SYMBOLS_FILE_PX;
            // Never closer than what keeps the whole plot in view.
            let fits = {
                let (min, max) = world_rect(rect);
                pose_for_rect(min, max, camera, view).distance
            };
            if level == ZoomLevel::Symbols {
                centred(rect, d.max(fits), camera.tilt, camera, view)
            } else {
                let tilt = if camera.projection == Projection::TopDown {
                    camera.tilt
                } else {
                    CODE_TILT
                };
                centred(rect, d * 0.5, tilt, camera, view)
            }
        }
    }
}

/// Where a level jump is aimed: a ground point and what lies there.
#[derive(Clone, Copy, Debug, Default)]
pub struct Focus {
    pub point: DVec2,
    pub hit: Hit,
}

impl Focus {
    /// The focus at the ground point `p`.
    #[must_use]
    pub fn at(world: &NavWorld, p: DVec2) -> Focus {
        Focus {
            point: p,
            hit: world.at(p),
        }
    }

    /// The focus on an entry of the city: its centre and its containers.
    #[must_use]
    pub fn on(world: &NavWorld, slot: Slot) -> Focus {
        let point = world.rect(slot).map_or(DVec2::ZERO, |r| {
            let (a, b) = world_rect(r);
            (a + b) * 0.5
        });
        Focus {
            point,
            hit: world.chain(slot),
        }
    }
}

/// The pose for zoom level `level` around `focus`, and the level that will
/// be in force there. With `levels`, the distance is adjusted (at most
/// [`MAX_LEVEL_STEPS`] evaluations) until the level function reports
/// `level` whether the map arrives from a coarser or a finer level; when no
/// distance gives it (a level the project skips, or a facade too low to
/// fill the view), the pose of the nearest level reached is returned.
/// Without `levels` (no scene yet) the first guess is returned as is.
#[must_use]
pub fn pose_for_level(
    level: ZoomLevel,
    world: &NavWorld,
    levels: Option<&Levels>,
    focus: &Focus,
    camera: &MapCamera,
    view: PxRect,
) -> (Pose, Option<ZoomLevel>) {
    let level = levels.map_or(level, |l| level.max(l.floor));
    let guess = first_guess(level, world, focus, camera, view);
    let Some(levels) = levels else {
        return (guess, None);
    };
    let first = adjust(level, guess, levels, camera, view);
    if first.1 == Some(level) || camera.projection == Projection::TopDown {
        return first;
    }
    // Tall, narrow buildings seen at a steep tilt can go from Files straight
    // to Code (their facade fills the view before they are 240 px wide): a
    // lower tilt shows less facade.
    let mut best = first;
    for tilt in LOWER_TILTS {
        if tilt >= guess.tilt {
            continue;
        }
        let lower = Pose { tilt, ..guess };
        let lower = centred_on(&lower, &guess, camera, view);
        let found = adjust(level, lower, levels, camera, view);
        if found.1 == Some(level) {
            return found;
        }
        let gap =
            |l: Option<ZoomLevel>| l.map_or(u8::MAX, |l| (l as i8 - level as i8).unsigned_abs());
        if gap(found.1) < gap(best.1) {
            best = found;
        }
    }
    best
}

/// Tilts tried, in order, when a level cannot be reached at the camera's.
const LOWER_TILTS: [f64; 3] = [
    30.0 * std::f64::consts::PI / 180.0,
    15.0 * std::f64::consts::PI / 180.0,
    0.0,
];

/// `pose` moved so the ground point at the centre of the view is the one
/// `like` has there.
fn centred_on(pose: &Pose, like: &Pose, camera: &MapCamera, view: PxRect) -> Pose {
    let a = like.on(camera);
    let mut b = pose.on(camera);
    let (cx, cy) = view_centre(&a, view);
    let c = DVec2::new(cx, cy);
    if let (Some(want), Some(got)) = (a.ground_point(c), b.ground_point(c)) {
        b.target += want - got;
    }
    Pose::of(&b)
}

/// Searches the distance (in log space, keeping the ground point at the
/// view's centre) for `level`.
fn adjust(
    level: ZoomLevel,
    guess: Pose,
    levels: &Levels,
    camera: &MapCamera,
    view: PxRect,
) -> (Pose, Option<ZoomLevel>) {
    let base = guess.on(camera);
    let (cx, cy) = view_centre(&base, view);
    let centre = DVec2::new(cx, cy);
    let anchor = base.ground_point(centre);
    let at = |d: f64| {
        let mut c = base;
        c.distance = d.clamp(MIN_DISTANCE, MAX_DISTANCE);
        if let (Some(a), Some(b)) = (anchor, c.ground_point(centre)) {
            c.target += a - b;
        }
        c
    };
    // Rank of a measured level against the wanted one: 0 is right, -1 too
    // coarse (come closer), 1 too fine (go farther).
    let rank = |c: &MapCamera| {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let (up, down) = levels.both_ways(c);
        let r = match (up.cmp(&level), down.cmp(&level)) {
            (Equal, Equal) => 0,
            (Greater, _) | (Equal, Greater) => 1,
            (Less, _) | (Equal, Less) => -1,
        };
        // What the map would show: a cold start's level, unless that is
        // the wanted one and arriving from a finer level would not be.
        (r, if up == level { down } else { up })
    };
    let mut best: Option<(u8, f64, ZoomLevel)> = None;
    let mut d = base.distance;
    let (mut near, mut far): (Option<f64>, Option<f64>) = (None, None);
    for _ in 0..MAX_LEVEL_STEPS {
        let c = at(d);
        let (r, lvl) = rank(&c);
        if r == 0 {
            return (Pose::of(&c), Some(level));
        }
        // Keep the closest level to the wanted one; ties keep the earlier.
        let gap = (lvl as i8 - level as i8).unsigned_abs();
        if best.is_none_or(|b| gap < b.0) {
            best = Some((gap, c.distance, lvl));
        }
        if r > 0 {
            near = Some(c.distance);
        } else {
            far = Some(c.distance);
        }
        let next = match (near, far) {
            (Some(n), Some(f)) => (n * f).sqrt(),
            (Some(n), None) => n * 2.0,
            (None, Some(f)) => f * 0.5,
            (None, None) => unreachable!("one of them was just set"),
        }
        .clamp(MIN_DISTANCE, MAX_DISTANCE);
        if (next / c.distance - 1.0).abs() < 1e-9 {
            break;
        }
        d = next;
    }
    let (_, dist, lvl) = best.expect("at least one evaluation");
    (Pose::of(&at(dist)), Some(lvl))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::level::fixture::levels;
    use crate::nav::world::fixture::world;
    use atlas_core::NodeId;

    const VIEW: PxRect = PxRect {
        x: 300,
        y: 60,
        width: 1300,
        height: 940,
    };

    fn camera() -> MapCamera {
        let mut c = MapCamera::default();
        c.set_viewport(1600, 1000);
        c
    }

    /// Every corner of `rect` projects inside `view`.
    fn inside(c: &MapCamera, rect: Rect, view: PxRect) -> bool {
        let (min, max) = world_rect(rect);
        [min, max, DVec2::new(min.x, max.y), DVec2::new(max.x, min.y)]
            .into_iter()
            .all(|p| {
                c.project(p.extend(0.0))
                    .is_some_and(|s| view.contains(s.x, s.y))
            })
    }

    #[test]
    fn a_rect_is_framed_inside_the_visible_area() {
        let w = world();
        let cam = camera();
        for id in [100u64, 150, 200, 10, 22] {
            let slot = w.find(NodeId(id)).unwrap();
            let r = w.rect(slot).unwrap();
            let (min, max) = world_rect(r);
            let pose = pose_for_rect(min, max, &cam, VIEW);
            assert!(inside(&pose.on(&cam), r, VIEW), "{id}");
        }
    }

    #[test]
    fn each_level_is_in_force_where_it_lands() {
        let w = world();
        let levels = levels();
        let cam = camera();
        let focus = Focus::on(&w, w.find(NodeId(120)).unwrap());
        for level in ZoomLevel::ALL {
            let (pose, got) = pose_for_level(level, &w, Some(&levels), &focus, &cam, VIEW);
            assert_eq!(got, Some(level), "{level:?}");
            let c = pose.on(&cam);
            assert_eq!(
                levels.both_ways(&c),
                (level, level),
                "{level:?} at {pose:?}"
            );
        }
    }

    #[test]
    fn levels_work_in_2d_too() {
        let w = world();
        let levels = levels();
        let mut cam = camera();
        cam.projection = Projection::TopDown;
        let focus = Focus::on(&w, w.find(NodeId(190)).unwrap());
        for level in ZoomLevel::ALL {
            let (pose, got) = pose_for_level(level, &w, Some(&levels), &focus, &cam, VIEW);
            assert_eq!(got, Some(level), "{level:?}");
            assert_eq!(levels.both_ways(&pose.on(&cam)), (level, level));
        }
    }

    #[test]
    fn a_small_project_never_goes_coarser_than_its_opening_level() {
        let w = world();
        let mut levels = levels();
        levels.floor = ZoomLevel::Files;
        let cam = camera();
        let focus = Focus::on(&w, w.find(NodeId(120)).unwrap());
        let (_, got) = pose_for_level(ZoomLevel::Systems, &w, Some(&levels), &focus, &cam, VIEW);
        assert_eq!(got, Some(ZoomLevel::Files));
    }

    #[test]
    fn an_unreachable_level_gives_the_nearest() {
        let w = world();
        // Flat buildings: no facade ever fills the view.
        let levels = crate::nav::level::fixture::levels_with(|_| 0.0);
        let cam = camera();
        let focus = Focus::on(&w, w.find(NodeId(120)).unwrap());
        let (_, got) = pose_for_level(ZoomLevel::Code, &w, Some(&levels), &focus, &cam, VIEW);
        assert_eq!(got, Some(ZoomLevel::Symbols));
    }

    #[test]
    fn symbols_frames_the_file_inside_the_view() {
        let w = world();
        let cam = MapCamera {
            tilt: 0.0,
            ..camera()
        };
        let slot = w.find(NodeId(130)).unwrap();
        let (pose, _) = pose_for_level(
            ZoomLevel::Symbols,
            &w,
            None,
            &Focus::on(&w, slot),
            &cam,
            VIEW,
        );
        assert!(inside(&pose.on(&cam), w.rect(slot).unwrap(), VIEW));
    }
}
