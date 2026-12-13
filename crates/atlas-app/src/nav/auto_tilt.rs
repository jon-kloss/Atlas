//! Tilt that follows zoom (SDD 17.2): "steeper when far and lower when
//! close, until the user sets it by hand" (#133).
//!
//! The SDD gives no numbers. Assumed (story #133, to be tuned on the Mac):
//! [`FAR_TILT`] at the fit-all view, [`NEAR_TILT`] where Symbols level
//! begins, linear in the logarithm of the distance between them and held
//! beyond. The tilt is the camera's: radians away from looking straight
//! down, so the "steeper" far view looks more nearly straight down.

use atlas_render::MapCamera;
use glam::DVec2;

use super::pose::Pose;
use super::target::{pose_for_rect, view_centre};
use super::world::{NavWorld, Slot, world_rect};
use crate::layout::PxRect;

/// Tilt at the fit-all view: 20 degrees from vertical.
pub const FAR_TILT: f64 = 20.0 * std::f64::consts::PI / 180.0;
/// Tilt where Symbols level begins: 60 degrees from vertical.
pub const NEAR_TILT: f64 = 60.0 * std::f64::consts::PI / 180.0;
/// A file is at Symbols level once its drawn plot is this wide, physical
/// pixels (SDD 4.2).
pub const SYMBOLS_START_PX: f64 = 240.0;

/// The two ends of the curve, as camera distances in cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TiltCurve {
    /// The fit-all distance: [`FAR_TILT`] here and farther.
    pub far: f64,
    /// Where Symbols begins: [`NEAR_TILT`] here and closer.
    pub near: f64,
}

impl TiltCurve {
    /// The tilt for a camera `distance` away: monotonic, never lower when
    /// closer, [`FAR_TILT`] at and beyond `far`, [`NEAR_TILT`] at and
    /// within `near`. A project so small that the ends meet takes
    /// [`NEAR_TILT`] wherever it is within `far`.
    #[must_use]
    pub fn tilt_for(&self, distance: f64) -> f64 {
        let (far, near) = (self.far, self.near);
        if !(distance.is_finite() && distance > 0.0 && far.is_finite() && near.is_finite()) {
            return FAR_TILT;
        }
        if near <= 0.0 || far <= near {
            return if distance <= far { NEAR_TILT } else { FAR_TILT };
        }
        let t = ((far.ln() - distance.ln()) / (far.ln() - near.ln())).clamp(0.0, 1.0);
        FAR_TILT + t * (NEAR_TILT - FAR_TILT)
    }

    /// The curve for `world` seen by `camera` in `view`: the distance that
    /// frames the whole city, and the distance at which a file plot
    /// `median_width` cells wide (drawn width, [`median_file_width`]) is
    /// drawn [`SYMBOLS_START_PX`] wide at the target.
    #[must_use]
    pub fn for_world(
        world: &NavWorld,
        median_width: f64,
        camera: &MapCamera,
        view: PxRect,
    ) -> Option<TiltCurve> {
        let (min, max) = world_rect(world.city_rect());
        let far = pose_for_rect(min, max, camera, view).distance;
        let near = median_width * px_per_cell_at_one(camera) / SYMBOLS_START_PX;
        (far.is_finite() && near.is_finite() && far > 0.0 && near > 0.0)
            .then_some(TiltCurve { far, near })
    }
}

/// The median drawn width of the file plots of `world`, cells; `None`
/// with no files. One pass over every file: computed once per city.
#[must_use]
pub fn median_file_width(world: &NavWorld) -> Option<f64> {
    let mut widths: Vec<f64> = (0..world.file_count())
        .filter_map(|i| u32::try_from(i).ok())
        .filter_map(|i| world.rect(Slot::File(i)))
        .map(|r| f64::from(r.w) * (1.0 - 2.0 * f64::from(atlas_scene::PLOT_INSET)))
        .filter(|w| *w > 0.0)
        .collect();
    if widths.is_empty() {
        return None;
    }
    let mid = widths.len() / 2;
    let (_, median, _) = widths.select_nth_unstable_by(mid, f64::total_cmp);
    Some(*median)
}

/// The pose with its tilt set to `tilt`, keeping the ground at the centre
/// of `view` where it was (so a pose framed for one tilt stays framed).
#[must_use]
pub fn retilt(pose: Pose, tilt: f64, camera: &MapCamera, view: PxRect) -> Pose {
    let mut c = pose.on(camera);
    let (cx, cy) = view_centre(&c, view);
    tilt_about(&mut c, DVec2::new(cx, cy), tilt);
    Pose::of(&c)
}

/// Physical pixels per cell at the target of `camera` one cell away.
fn px_per_cell_at_one(camera: &MapCamera) -> f64 {
    camera.viewport.y.max(1.0) / (2.0 * (camera.fov_y * 0.5).tan())
}

/// Sets the tilt while keeping the ground under `at` where it is on screen
/// (so a zoom about the pointer stays about the pointer).
pub fn tilt_about(camera: &mut MapCamera, at: DVec2, tilt: f64) {
    let before = camera.ground_point(at);
    camera.set_tilt(tilt);
    if let (Some(b), Some(a)) = (before, camera.ground_point(at)) {
        camera.target += b - a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::world::fixture;

    const CURVE: TiltCurve = TiltCurve {
        far: 10_000.0,
        near: 100.0,
    };

    #[test]
    fn ends_hold_beyond_the_range() {
        assert_eq!(CURVE.tilt_for(10_000.0), FAR_TILT);
        assert_eq!(CURVE.tilt_for(1.0e6), FAR_TILT);
        assert!((CURVE.tilt_for(100.0) - NEAR_TILT).abs() < 1e-12);
        assert_eq!(CURVE.tilt_for(1.0), NEAR_TILT);
    }

    #[test]
    fn linear_in_log_distance() {
        // 1,000 is halfway between 100 and 10,000 in log terms.
        let mid = (FAR_TILT + NEAR_TILT) * 0.5;
        assert!((CURVE.tilt_for(1_000.0) - mid).abs() < 1e-12);
    }

    #[test]
    fn monotonic_lower_when_far() {
        let mut last = f64::INFINITY;
        let mut d = 1.0;
        while d < 1.0e6 {
            let t = CURVE.tilt_for(d);
            assert!(t <= last, "tilt rose with distance at {d}");
            assert!((FAR_TILT..=NEAR_TILT).contains(&t));
            last = t;
            d *= 1.07;
        }
    }

    #[test]
    fn bad_input_and_tiny_projects() {
        assert_eq!(CURVE.tilt_for(f64::NAN), FAR_TILT);
        assert_eq!(CURVE.tilt_for(0.0), FAR_TILT);
        let tiny = TiltCurve {
            far: 50.0,
            near: 80.0,
        };
        assert_eq!(tiny.tilt_for(40.0), NEAR_TILT);
        assert_eq!(tiny.tilt_for(60.0), FAR_TILT);
    }

    #[test]
    fn a_world_gives_far_beyond_near() {
        let world = fixture::world();
        let mut cam = MapCamera::default();
        cam.set_viewport(1280, 800);
        let view = PxRect {
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
        };
        let w = median_file_width(&world).expect("files");
        let c = TiltCurve::for_world(&world, w, &cam, view).expect("a curve");
        assert!(c.far > c.near, "{c:?}");
        // The fit-all view of the fixture is at FAR_TILT.
        let (min, max) = world_rect(world.city_rect());
        let fit = pose_for_rect(min, max, &cam, view);
        assert_eq!(c.tilt_for(fit.distance), FAR_TILT);
    }

    #[test]
    fn retilting_a_pose_keeps_the_view_centre() {
        let mut cam = MapCamera::default();
        cam.set_viewport(1600, 1000);
        let view = PxRect {
            x: 300,
            y: 60,
            width: 1300,
            height: 940,
        };
        cam.set_tilt(1.0);
        let p = pose_for_rect(DVec2::ZERO, DVec2::new(500.0, 400.0), &cam, view);
        let (cx, cy) = view_centre(&cam, view);
        let at = DVec2::new(cx, cy);
        let g = p.on(&cam).ground_point(at).unwrap();
        let q = retilt(p, 0.2, &cam, view);
        assert!((q.tilt - 0.2).abs() < 1e-12);
        assert!((q.on(&cam).ground_point(at).unwrap() - g).length() < 1e-6);
    }

    #[test]
    fn tilting_about_a_point_keeps_it() {
        let mut cam = MapCamera::default();
        cam.set_viewport(1280, 800);
        cam.fit(DVec2::ZERO, DVec2::new(1000.0, 800.0));
        let at = DVec2::new(900.0, 600.0);
        let g = cam.ground_point(at).unwrap();
        tilt_about(&mut cam, at, 0.9);
        assert_eq!(cam.tilt, 0.9);
        assert!((cam.ground_point(at).unwrap() - g).length() < 1e-6);
    }
}
