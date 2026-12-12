//! [`Pose`]: the part of the map camera that navigation moves. World
//! positions stay `f64` (SDD 18.5); nothing here works in screen space.

use atlas_render::MapCamera;
use glam::DVec2;
use std::f64::consts::TAU;

/// The camera's distance limits (`atlas_render`'s `MIN_DISTANCE` and
/// `MAX_DISTANCE`, which it does not export); a test checks them against
/// the camera's own clamping.
pub const MIN_DISTANCE: f64 = 1.0;
pub const MAX_DISTANCE: f64 = 1.0e7;
/// The camera's steepest tilt (`atlas_render`'s `MAX_TILT`), checked the
/// same way.
pub const MAX_TILT: f64 = 70.0 * std::f64::consts::PI / 180.0;

/// Where the camera looks from: the ground point at the centre of the view,
/// the eye's distance from it (cells), the heading (radians clockwise from
/// north) and the tilt (radians from straight down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub target: DVec2,
    pub distance: f64,
    pub heading: f64,
    pub tilt: f64,
}

impl Pose {
    /// The pose of `camera`.
    #[must_use]
    pub fn of(camera: &MapCamera) -> Pose {
        Pose {
            target: camera.target,
            distance: camera.distance,
            heading: camera.heading,
            tilt: camera.tilt,
        }
    }

    /// The pose within the camera's limits: distance clamped to
    /// `MIN_DISTANCE..=MAX_DISTANCE`, tilt to `0..=MAX_TILT`, heading in
    /// `0..TAU`. A field that is not finite keeps `fallback`'s value.
    #[must_use]
    pub fn clamped(self, fallback: &Pose) -> Pose {
        let finite = |v: f64, f: f64| if v.is_finite() { v } else { f };
        Pose {
            target: if self.target.is_finite() {
                self.target
            } else {
                fallback.target
            },
            distance: finite(self.distance, fallback.distance).clamp(MIN_DISTANCE, MAX_DISTANCE),
            heading: finite(self.heading, fallback.heading).rem_euclid(TAU),
            tilt: finite(self.tilt, fallback.tilt).clamp(0.0, MAX_TILT),
        }
    }

    /// Writes the pose into `camera`, within its limits.
    pub fn apply(&self, camera: &mut MapCamera) {
        let p = self.clamped(&Pose::of(camera));
        camera.target = p.target;
        camera.distance = p.distance;
        camera.heading = p.heading;
        camera.tilt = p.tilt;
    }

    /// `camera` with this pose.
    #[must_use]
    pub fn on(&self, camera: &MapCamera) -> MapCamera {
        let mut c = *camera;
        self.apply(&mut c);
        c
    }

    /// Whether two poses are the same place, to a small tolerance.
    #[must_use]
    pub fn same_place(&self, other: &Pose) -> bool {
        let scale = self.distance.min(other.distance).max(1e-9);
        self.target.distance(other.target) <= 1e-6 * scale.max(1.0)
            && (self.distance / other.distance).ln().abs() <= 1e-6
            && heading_delta(self.heading, other.heading).abs() <= 1e-6
            && (self.tilt - other.tilt).abs() <= 1e-6
    }
}

/// The signed turn from heading `from` to heading `to` along the shorter
/// arc, in `-PI..PI` radians.
#[must_use]
pub fn heading_delta(from: f64, to: f64) -> f64 {
    use std::f64::consts::PI;
    (to - from + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn round_trips_through_the_camera() {
        let pose = Pose {
            target: DVec2::new(1e9 + 0.25, -3.5),
            distance: 42.0,
            heading: 1.0,
            tilt: 0.5,
        };
        let cam = pose.on(&MapCamera::default());
        assert_eq!(Pose::of(&cam), pose);
    }

    #[test]
    fn apply_keeps_the_camera_limits() {
        let mut cam = MapCamera::default();
        Pose {
            target: DVec2::new(f64::NAN, 0.0),
            distance: 0.0,
            heading: -PI / 2.0,
            tilt: 3.0,
        }
        .apply(&mut cam);
        assert_eq!(cam.target, MapCamera::default().target);
        assert_eq!(cam.distance, MIN_DISTANCE);
        assert!((cam.heading - 1.5 * PI).abs() < 1e-12);
        assert_eq!(cam.tilt, MAX_TILT);
    }

    #[test]
    fn limits_match_the_camera() {
        let mut cam = MapCamera::default();
        cam.zoom_about(DVec2::ZERO, 1e-30);
        assert_eq!(cam.distance, MIN_DISTANCE);
        cam.zoom_about(DVec2::ZERO, 1e30);
        assert_eq!(cam.distance, MAX_DISTANCE);
        cam.set_tilt(10.0);
        assert_eq!(cam.tilt, MAX_TILT);
    }

    #[test]
    fn heading_delta_takes_the_short_way() {
        let d = heading_delta(350f64.to_radians(), 10f64.to_radians());
        assert!((d - 20f64.to_radians()).abs() < 1e-12, "{d}");
        let d = heading_delta(10f64.to_radians(), 350f64.to_radians());
        assert!((d + 20f64.to_radians()).abs() < 1e-12, "{d}");
        assert_eq!(heading_delta(1.0, 1.0), 0.0);
    }
}
