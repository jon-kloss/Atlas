//! The fixed slow orbit that keeps the scene moving while input forwarding
//! does not exist yet (#12), so compositing can be judged in motion.

use atlas_render::MapCamera;
use glam::DVec2;

/// One full turn around the city takes this long.
pub const ORBIT_PERIOD_SECS: f64 = 90.0;
/// Fixed tilt away from a plan view.
pub const ORBIT_TILT_DEG: f64 = 50.0;

/// The camera `elapsed_secs` into the orbit: framed on `min..max` (cells),
/// heading turning clockwise at one turn per [`ORBIT_PERIOD_SECS`], for a
/// viewport of `width` by `height` physical pixels.
#[must_use]
pub fn orbit_camera(
    elapsed_secs: f64,
    min: DVec2,
    max: DVec2,
    width: u32,
    height: u32,
) -> MapCamera {
    let mut camera = MapCamera::default();
    camera.set_viewport(width, height);
    camera.set_tilt(ORBIT_TILT_DEG.to_radians());
    camera.rotate(std::f64::consts::TAU * elapsed_secs.max(0.0) / ORBIT_PERIOD_SECS);
    camera.fit(min, max);
    camera
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: DVec2 = DVec2::ZERO;
    const MAX: DVec2 = DVec2::new(400.0, 300.0);

    #[test]
    fn starts_facing_north_and_turns_slowly() {
        let c0 = orbit_camera(0.0, MIN, MAX, 1280, 800);
        assert!(c0.heading.abs() < 1e-12);
        let c1 = orbit_camera(1.0, MIN, MAX, 1280, 800);
        let per_second = c1.heading - c0.heading;
        assert!((per_second - std::f64::consts::TAU / ORBIT_PERIOD_SECS).abs() < 1e-12);
    }

    #[test]
    fn full_period_returns_to_start() {
        let c = orbit_camera(ORBIT_PERIOD_SECS, MIN, MAX, 1280, 800);
        let h = c.heading.rem_euclid(std::f64::consts::TAU);
        assert!(h < 1e-9 || (std::f64::consts::TAU - h) < 1e-9);
    }

    #[test]
    fn keeps_city_centred_and_tilt_fixed() {
        let c = orbit_camera(12.5, MIN, MAX, 2560, 1440);
        assert_eq!(c.target, (MIN + MAX) * 0.5);
        assert!((c.tilt - ORBIT_TILT_DEG.to_radians()).abs() < 1e-12);
        assert_eq!(c.viewport, DVec2::new(2560.0, 1440.0));
    }

    #[test]
    fn zero_size_viewport_stays_finite() {
        let c = orbit_camera(3.0, MIN, MAX, 0, 0);
        assert!(c.distance.is_finite() && c.distance > 0.0);
    }
}
