//! Keyboard focus on the map (#132, SDD 17.2 and 17.4): a building the
//! keyboard is on, distinct from the selection. Tab puts it on a building,
//! the arrow keys move it to the next building in a screen direction, Enter
//! selects it and a second Enter zooms into it, Esc clears it.
//!
//! The search only ever looks at the plots in view: [`files_in_view`] walks
//! the containers that meet the visible ground, never the whole city.

use std::cmp::Ordering;

use atlas_render::MapCamera;
use glam::{DVec2, DVec3};

use crate::layout::PxRect;
use crate::native_input::Dir;
use crate::nav::world::{NavWorld, Slot, world_rect};

/// The share of the view's width and height kept clear at each edge: a
/// focus move that lands closer to the edge than this pans the camera to
/// bring the building back to the centre.
pub const KEEP_IN_VIEW_MARGIN: f64 = 0.1;

/// Half the cone a direction accepts, radians: 90 degrees in all.
const HALF_CONE: f64 = std::f64::consts::FRAC_PI_4;

/// The ground direction that the screen direction `dir` points along, for a
/// camera facing `heading` (radians clockwise from north). Up is away from
/// the viewer.
#[must_use]
pub fn ground_dir(dir: Dir, heading: f64) -> DVec2 {
    let (sin, cos) = heading.sin_cos();
    let up = DVec2::new(sin, cos);
    let right = DVec2::new(cos, -sin);
    match dir {
        Dir::Up => up,
        Dir::Down => -up,
        Dir::Right => right,
        Dir::Left => -right,
    }
}

/// The next building from `from` in the screen direction `dir`: among
/// `candidates` (an id and a world position each), the nearest whose
/// position lies within a 90 degree cone around the direction, for a camera
/// facing `heading`. `tie` orders candidates at the same distance (by
/// path). A candidate at `from` itself is never next.
pub fn next_in_direction<T>(
    from: DVec2,
    dir: Dir,
    heading: f64,
    candidates: impl IntoIterator<Item = (T, DVec2)>,
    tie: impl Fn(&T, &T) -> Ordering,
) -> Option<T> {
    let d = ground_dir(dir, heading);
    let cos_cone = HALF_CONE.cos() - 1e-9;
    let mut best: Option<(f64, T)> = None;
    for (id, at) in candidates {
        let v = at - from;
        let len = v.length();
        if !len.is_finite() || len < 1e-9 || v.dot(d) / len < cos_cone {
            continue;
        }
        let better = match &best {
            None => true,
            Some((l, b)) => {
                if (len - l).abs() <= 1e-9 * l.max(1.0) {
                    tie(&id, b) == Ordering::Less
                } else {
                    len < *l
                }
            }
        };
        if better {
            best = Some((len, id));
        }
    }
    best.map(|(_, id)| id)
}

/// A file plot in view: its index in the city, its centre on the ground and
/// where that centre is on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InView {
    pub file: u32,
    pub world: DVec2,
    pub screen: DVec2,
}

/// The centre of file `file`'s plot on the ground.
#[must_use]
pub fn file_centre(world: &NavWorld, file: u32) -> Option<DVec2> {
    let (a, b) = world_rect(world.rect(Slot::File(file))?);
    Some((a + b) * 0.5)
}

/// `view`, or the whole viewport when it is empty.
fn view_or_all(camera: &MapCamera, view: PxRect) -> (DVec2, DVec2) {
    if view.is_empty() {
        (DVec2::ZERO, camera.viewport)
    } else {
        let min = DVec2::new(f64::from(view.x), f64::from(view.y));
        (
            min,
            min + DVec2::new(f64::from(view.width), f64::from(view.height)),
        )
    }
}

/// How far from the target, in camera distances, the visible ground is
/// taken to reach: near the horizon a plot covers less than a pixel.
const FAR: f64 = 20.0;

/// The ground the view sees, as a world rectangle: the bounds of the ground
/// points under a grid of screen points. In a column that crosses the
/// horizon the last point that still reaches the ground is found by
/// bisection, so the far plots below the horizon are inside; nothing is
/// taken farther than [`FAR`] camera distances from the target. `None` when
/// no point reaches the ground.
fn visible_ground(camera: &MapCamera, view: PxRect) -> Option<(DVec2, DVec2)> {
    let (min, max) = view_or_all(camera, view);
    let far = camera.distance * FAR;
    let clamp = |g: DVec2| {
        let d = g - camera.target;
        let l = d.length();
        if l > far {
            camera.target + d * (far / l)
        } else {
            g
        }
    };
    let mut lo = DVec2::splat(f64::INFINITY);
    let mut hi = DVec2::splat(f64::NEG_INFINITY);
    let mut add = |g: DVec2| {
        let g = clamp(g);
        lo = lo.min(g);
        hi = hi.max(g);
    };
    const STEPS: u32 = 8;
    for i in 0..=STEPS {
        let x = min.x + (max.x - min.x) * f64::from(i) / f64::from(STEPS);
        // From the bottom of the view up: the ground recedes.
        let mut last_hit: Option<f64> = None;
        for j in (0..=STEPS).rev() {
            let y = min.y + (max.y - min.y) * f64::from(j) / f64::from(STEPS);
            match camera.ground_point(DVec2::new(x, y)) {
                Some(g) => {
                    add(g);
                    last_hit = Some(y);
                }
                None => {
                    if let Some(mut below) = last_hit {
                        let mut above = y;
                        for _ in 0..24 {
                            let mid = (below + above) * 0.5;
                            match camera.ground_point(DVec2::new(x, mid)) {
                                Some(g) => {
                                    add(g);
                                    below = mid;
                                }
                                None => above = mid,
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    (lo.x <= hi.x).then_some((lo, hi))
}

/// The file plots inside `lo..hi` on the ground whose centres are on screen
/// inside `view`.
fn files_in_box(
    world: &NavWorld,
    camera: &MapCamera,
    view: PxRect,
    lo: DVec2,
    hi: DVec2,
) -> Vec<InView> {
    let (min, max) = view_or_all(camera, view);
    world
        .files_in(lo, hi)
        .into_iter()
        .filter_map(|file| {
            let at = file_centre(world, file)?;
            let screen = camera.project(DVec3::new(at.x, at.y, 0.0))?;
            let inside = screen.cmpge(min).all() && screen.cmplt(max).all();
            inside.then_some(InView {
                file,
                world: at,
                screen,
            })
        })
        .collect()
}

/// The file plots whose centres are on screen inside `view` (physical
/// pixels; empty means the whole viewport). Every plot in view: for tests
/// and small views; the keys search outward with [`search_out`].
#[must_use]
pub fn files_in_view(world: &NavWorld, camera: &MapCamera, view: PxRect) -> Vec<InView> {
    match visible_ground(camera, view) {
        Some((lo, hi)) => files_in_box(world, camera, view, lo, hi),
        None => Vec::new(),
    }
}

/// First search radius around a point, in cells.
const FIRST_RADIUS: f64 = 16.0;

/// Searches the plots in view outward from the ground point `at`: squares
/// of doubling half-side `r`, each clipped to the visible ground. `pick`
/// chooses among the plots of one square and says how far its choice is
/// from `at`; a choice within `r` cannot be beaten by a plot outside the
/// square, so the search stops there. The cost grows with the plots near
/// `at`, not with all the plots in view (a zoomed-out view of a large city
/// holds most of it).
pub fn search_out<T>(
    world: &NavWorld,
    camera: &MapCamera,
    view: PxRect,
    at: DVec2,
    mut pick: impl FnMut(&[InView]) -> Option<(T, f64)>,
) -> Option<T> {
    let (lo, hi) = visible_ground(camera, view)?;
    let mut r = FIRST_RADIUS;
    loop {
        let (a, b) = (
            (at - DVec2::splat(r)).max(lo),
            (at + DVec2::splat(r)).min(hi),
        );
        let covers = at.x - r <= lo.x && at.y - r <= lo.y && at.x + r >= hi.x && at.y + r >= hi.y;
        if a.x <= b.x && a.y <= b.y {
            let found = pick(&files_in_box(world, camera, view, a, b));
            match found {
                Some((t, d)) if d <= r || covers => return Some(t),
                None if covers => return None,
                _ => {}
            }
        } else if covers {
            return None;
        }
        if !r.is_finite() {
            return None;
        }
        r *= 2.0;
    }
}

/// The building Tab puts the focus on, among `in_view`: the one nearest
/// the ground point `centre` (the centre of the view), with its distance.
/// `tie` orders files at the same distance.
pub fn nearest_to(
    in_view: &[InView],
    centre: DVec2,
    tie: impl Fn(u32, u32) -> Ordering,
) -> Option<(u32, f64)> {
    in_view
        .iter()
        .map(|v| (v.file, v.world.distance(centre)))
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| tie(a.0, b.0)))
}

/// Whether the ground point `at` is on screen inside `view`.
#[must_use]
pub fn in_view(camera: &MapCamera, view: PxRect, at: DVec2) -> bool {
    let (min, max) = view_or_all(camera, view);
    camera
        .project(DVec3::new(at.x, at.y, 0.0))
        .is_some_and(|s| s.cmpge(min).all() && s.cmplt(max).all())
}

/// Keeps the ground point `at` in view: when it is outside `view` shrunk
/// by [`KEEP_IN_VIEW_MARGIN`] on each side, the camera pans so it sits at
/// the view's centre. Returns whether the camera moved.
pub fn keep_in_view(camera: &mut MapCamera, view: PxRect, at: DVec2) -> bool {
    let (min, max) = view_or_all(camera, view);
    let margin = (max - min) * KEEP_IN_VIEW_MARGIN;
    let inside = camera
        .project(DVec3::new(at.x, at.y, 0.0))
        .is_some_and(|s| s.cmpge(min + margin).all() && s.cmple(max - margin).all());
    if inside {
        return false;
    }
    let centre = (min + max) * 0.5;
    match camera.ground_point(centre) {
        Some(g) => camera.target += at - g,
        None => camera.target = at,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::world::fixture::world;
    use atlas_core::NodeId;

    fn id_of(w: &NavWorld, f: u32) -> u64 {
        w.node(Slot::File(f)).unwrap().0
    }

    fn slot_of(w: &NavWorld, id: u64) -> u32 {
        match w.find(NodeId(id)).unwrap() {
            Slot::File(f) => f,
            s => panic!("{s:?} is not a file"),
        }
    }

    /// Every file of the fixture city as a candidate.
    fn all(w: &NavWorld) -> Vec<(u32, DVec2)> {
        (0..w.file_count() as u32)
            .map(|f| (f, file_centre(w, f).unwrap()))
            .collect()
    }

    fn next(w: &NavWorld, from: u64, dir: Dir, heading_deg: f64) -> Option<u64> {
        let f = slot_of(w, from);
        let at = file_centre(w, f).unwrap();
        next_in_direction(at, dir, heading_deg.to_radians(), all(w), |a, b| {
            id_of(w, *a).cmp(&id_of(w, *b))
        })
        .map(|f| id_of(w, f))
    }

    #[test]
    fn directions_turn_with_the_heading() {
        // Module 21 (files 140 to 179): eight plots a row 14 cells apart,
        // rows 45 cells apart. Row 0 is the northernmost.
        let w = world();
        // File 150 is row 1, column 2 of module 21.
        let east = Some(151);
        let west = Some(149);
        let north = Some(142);
        let south = Some(158);
        let cases = [
            (0.0, [north, south, west, east]),
            (90.0, [east, west, north, south]),
            (180.0, [south, north, east, west]),
            (270.0, [west, east, south, north]),
        ];
        for (heading, [up, down, left, right]) in cases {
            assert_eq!(next(&w, 150, Dir::Up, heading), up, "up at {heading}");
            assert_eq!(next(&w, 150, Dir::Down, heading), down, "down at {heading}");
            assert_eq!(next(&w, 150, Dir::Left, heading), left, "left at {heading}");
            assert_eq!(
                next(&w, 150, Dir::Right, heading),
                right,
                "right at {heading}"
            );
        }
    }

    #[test]
    fn the_edge_of_the_city_has_no_next_and_the_cone_is_ninety_degrees() {
        let w = world();
        // File 100 is the north-west corner of module 20.
        assert_eq!(next(&w, 100, Dir::Up, 0.0), None);
        assert_eq!(next(&w, 100, Dir::Left, 0.0), None);
        // A point straight across the cone's edge (exactly 45 degrees) is
        // in; just past it is out.
        let c = [(1u32, DVec2::new(10.0, 10.0)), (2, DVec2::new(10.0, 10.1))];
        let got = next_in_direction(DVec2::ZERO, Dir::Right, 0.0, c, |a, b| a.cmp(b));
        assert_eq!(got, Some(1));
        let c = [(2u32, DVec2::new(10.0, 10.1))];
        assert_eq!(
            next_in_direction(DVec2::ZERO, Dir::Right, 0.0, c, |a, b| a.cmp(b)),
            None
        );
    }

    #[test]
    fn ties_break_by_the_given_order() {
        let c = [
            ("src/b.rs", DVec2::new(5.0, 1.0)),
            ("src/a.rs", DVec2::new(5.0, -1.0)),
            ("src/c.rs", DVec2::new(9.0, 0.0)),
        ];
        let got = next_in_direction(DVec2::ZERO, Dir::Right, 0.0, c, |a, b| a.cmp(b));
        assert_eq!(got, Some("src/a.rs"));
        let c = [("x", DVec2::ZERO), ("y", DVec2::new(f64::NAN, 0.0))];
        assert_eq!(
            next_in_direction(DVec2::ZERO, Dir::Up, 0.0, c, |a, b| a.cmp(b)),
            None
        );
    }

    fn camera_over(w: &NavWorld, id: u64, margin: f64) -> MapCamera {
        let (min, max) = world_rect(w.rect(w.find(NodeId(id)).unwrap()).unwrap());
        let mut cam = MapCamera::default();
        cam.set_viewport(1600, 1000);
        cam.set_tilt(0.0);
        cam.fit(min - DVec2::splat(margin), max + DVec2::splat(margin));
        cam
    }

    #[test]
    fn files_in_view_are_those_on_screen_only() {
        let w = world();
        let cam = camera_over(&w, 150, 20.0);
        let got = files_in_view(&w, &cam, PxRect::default());
        let ids: Vec<u64> = got.iter().map(|v| id_of(&w, v.file)).collect();
        assert!(ids.contains(&150) && ids.contains(&149) && ids.contains(&151));
        assert!(ids.len() < w.file_count() / 4, "{ids:?}");
        for v in &got {
            assert!(v.screen.x >= 0.0 && v.screen.x < 1600.0);
            assert!(v.screen.y >= 0.0 && v.screen.y < 1000.0);
        }
        // A panel covering the left half leaves only the files right of
        // the middle.
        let half = PxRect {
            x: 800,
            y: 0,
            width: 800,
            height: 1000,
        };
        let right = files_in_view(&w, &cam, half);
        assert!(!right.is_empty() && right.len() < got.len());
        assert!(right.iter().all(|v| v.screen.x >= 800.0));
        // Looking at the horizon from far off the city: nothing.
        let mut away = cam;
        away.target = DVec2::new(-1e5, 1e5);
        assert!(files_in_view(&w, &away, PxRect::default()).is_empty());
    }

    #[test]
    fn the_search_outward_finds_what_a_full_scan_finds() {
        let w = world();
        // Zoomed out over the whole city, tilted: many plots in view.
        let mut cam = camera_over(&w, 150, 200.0);
        cam.set_tilt(0.6);
        let all = files_in_view(&w, &cam, PxRect::default());
        assert!(all.len() > 100, "{}", all.len());
        let tie = |a: u32, b: u32| a.cmp(&b);
        let centre = cam.ground_point(DVec2::new(800.0, 500.0)).unwrap();
        let full = nearest_to(&all, centre, tie).map(|x| x.0);
        let near = search_out(&w, &cam, PxRect::default(), centre, |v| {
            nearest_to(v, centre, tie)
        });
        assert_eq!(near, full);
        for f in [slot_of(&w, 100), slot_of(&w, 150), slot_of(&w, 219)] {
            let at = file_centre(&w, f).unwrap();
            for dir in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
                let next = |v: &[InView]| {
                    let c = v.iter().filter(|x| x.file != f).map(|x| (x.file, x.world));
                    let n = next_in_direction(at, dir, cam.heading, c, |a, b| a.cmp(b))?;
                    Some((n, file_centre(&w, n)?.distance(at)))
                };
                assert_eq!(
                    search_out(&w, &cam, PxRect::default(), at, next),
                    next(&all).map(|x| x.0),
                    "{f} {dir:?}"
                );
            }
        }
    }

    #[test]
    fn plots_up_to_the_horizon_are_in_view() {
        let w = world();
        let mut cam = camera_over(&w, 100, 40.0);
        cam.set_tilt(70f64.to_radians());
        let got = files_in_view(&w, &cam, PxRect::default());
        // Every plot whose centre projects inside the screen is found.
        let want = (0..w.file_count() as u32)
            .filter(|&f| in_view(&cam, PxRect::default(), file_centre(&w, f).unwrap()))
            .count();
        assert!(want > 0);
        assert_eq!(got.len(), want);
    }

    #[test]
    fn keep_in_view_pans_only_when_near_the_edge() {
        let w = world();
        let mut cam = camera_over(&w, 150, 40.0);
        let at = file_centre(&w, slot_of(&w, 150)).unwrap();
        let before = cam;
        assert!(!keep_in_view(&mut cam, PxRect::default(), at));
        assert_eq!(cam, before);
        let far = file_centre(&w, slot_of(&w, 219)).unwrap();
        assert!(keep_in_view(&mut cam, PxRect::default(), far));
        let s = cam.project(far.extend(0.0)).unwrap();
        assert!((s - DVec2::new(800.0, 500.0)).length() < 1e-6, "{s}");
    }
}
