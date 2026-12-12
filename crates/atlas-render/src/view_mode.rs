//! Switching between the 3D map and the 2D map (SDD 17.4 "2D mode", #115).
//!
//! The 2D map is the same city drawn flat from straight above: an
//! orthographic camera ([`Projection::TopDown`]), every building at its
//! footprint and its lens height shown as shade (the renderer's flatness,
//! [`Renderer::set_flat`](crate::Renderer::set_flat)).
//!
//! The switch takes [`FLAT_TWEEN_MS`](crate::FLAT_TWEEN_MS) on the one
//! animation clock ([`Animations::start_flat`]). Into 2D: the buildings sink
//! and the shade fades in while the camera tilts down to straight above,
//! then the projection turns orthographic. Out of 2D: the projection turns
//! perspective first (at tilt 0 and the matched scale the picture does not
//! change), then the buildings rise while the camera tilts back to where it
//! was. With reduced motion both cut in one frame. Target, distance and
//! heading never change, so the place and the zoom stay put.
//!
//! No GPU types: the caller calls [`ModeSwitch::update`] before preparing
//! each frame, and the renderer takes the flatness from the clock.

use crate::{Animations, MapCamera, Projection};

/// The mode asked for and the 3D tilt to come back to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModeSwitch {
    two_d: bool,
    /// The tilt the 3D map had when 2D was asked for.
    tilt_3d: f64,
    /// The camera has reached the mode asked for; `update` leaves it alone.
    settled: bool,
}

impl Default for ModeSwitch {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeSwitch {
    /// The 3D map, settled.
    #[must_use]
    pub fn new() -> Self {
        Self {
            two_d: false,
            tilt_3d: 0.0,
            settled: true,
        }
    }

    /// A map that opens in 2D (SDD 17.5 "Start in 2D", 17.3 low-power
    /// mode): the camera turns orthographic and the clock flat at once, and
    /// leaving 2D tilts the camera to `tilt_3d`.
    pub fn start_in_2d(camera: &mut MapCamera, animations: &mut Animations, tilt_3d: f64) -> Self {
        camera.projection = Projection::TopDown;
        animations.set_flat(1.0);
        Self {
            two_d: true,
            tilt_3d: if tilt_3d.is_finite() { tilt_3d } else { 0.0 },
            settled: true,
        }
    }

    /// Whether the 2D map is asked for (it may still be on its way).
    #[must_use]
    pub fn is_2d(&self) -> bool {
        self.two_d
    }

    /// Asks for the 2D map (`true`) or the 3D map at `now_ms`. Asking for
    /// the mode already asked for does nothing.
    pub fn set_2d(
        &mut self,
        on: bool,
        camera: &mut MapCamera,
        animations: &mut Animations,
        now_ms: f64,
    ) {
        if on == self.two_d {
            return;
        }
        // Remember the 3D tilt only when leaving a settled 3D map; a switch
        // back mid-way keeps the one from before.
        if on && camera.projection == Projection::Perspective && animations.flat(now_ms) <= 0.0 {
            self.tilt_3d = camera.tilt;
        }
        self.two_d = on;
        self.settled = false;
        animations.start_flat(now_ms, if on { 1.0 } else { 0.0 });
        self.update(camera, animations, now_ms);
    }

    /// Switches to the other mode.
    pub fn toggle(&mut self, camera: &mut MapCamera, animations: &mut Animations, now_ms: f64) {
        self.set_2d(!self.two_d, camera, animations, now_ms);
    }

    /// Puts the camera where the switch is at `now_ms`. Call before
    /// preparing every frame; it does nothing once the switch has settled,
    /// so tilting by hand in 3D is not overridden.
    pub fn update(&mut self, camera: &mut MapCamera, animations: &Animations, now_ms: f64) {
        if self.settled {
            return;
        }
        let flat = f64::from(animations.flat(now_ms));
        if self.two_d && flat >= 1.0 {
            camera.projection = Projection::TopDown;
            self.settled = true;
            return;
        }
        camera.projection = Projection::Perspective;
        camera.set_tilt(self.tilt_3d * (1.0 - flat));
        if !self.two_d && flat <= 0.0 {
            self.settled = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FLAT_TWEEN_MS;
    use glam::DVec2;

    fn camera() -> MapCamera {
        MapCamera {
            target: DVec2::new(40.0, -12.0),
            distance: 300.0,
            heading: 0.8,
            tilt: 0.6,
            ..MapCamera::default()
        }
    }

    /// Runs the clock to `now`, drawing a frame there.
    fn frame(s: &mut ModeSwitch, c: &mut MapCamera, a: &mut Animations, now: f64) -> f32 {
        s.update(c, a, now);
        let flat = a.flat(now);
        a.frame_drawn(now);
        flat
    }

    #[test]
    fn into_2d_tilts_down_then_turns_orthographic() {
        let (mut s, mut c, mut a) = (ModeSwitch::new(), camera(), Animations::new());
        let start = c;
        s.set_2d(true, &mut c, &mut a, 1000.0);
        assert!(s.is_2d() && a.active(1000.0));
        assert_eq!(c.projection, Projection::Perspective);
        let mut last_tilt = c.tilt;
        let mut last_flat = 0.0;
        for t in [1050.0, 1150.0, 1250.0] {
            let flat = frame(&mut s, &mut c, &mut a, t);
            assert!(flat > last_flat && flat < 1.0, "{t}: {flat}");
            assert!(c.tilt < last_tilt, "{t}: {}", c.tilt);
            assert_eq!(c.projection, Projection::Perspective);
            assert!((c.tilt - start.tilt * f64::from(1.0 - flat)).abs() < 1e-6);
            (last_tilt, last_flat) = (c.tilt, flat);
        }
        let flat = frame(&mut s, &mut c, &mut a, 1000.0 + FLAT_TWEEN_MS);
        assert_eq!(flat, 1.0);
        assert_eq!(c.projection, Projection::TopDown);
        assert_eq!(c.effective_tilt(), 0.0);
        assert!(!a.active(1400.0));
        // Place and zoom never moved.
        assert_eq!(
            (c.target, c.distance, c.heading),
            (start.target, start.distance, start.heading)
        );
    }

    #[test]
    fn out_of_2d_restores_the_tilt() {
        let (mut s, mut c, mut a) = (ModeSwitch::new(), camera(), Animations::new());
        s.set_2d(true, &mut c, &mut a, 0.0);
        frame(&mut s, &mut c, &mut a, 1000.0);
        assert_eq!(c.projection, Projection::TopDown);
        s.toggle(&mut c, &mut a, 2000.0);
        assert!(!s.is_2d());
        // Perspective at once, still looking straight down.
        assert_eq!(c.projection, Projection::Perspective);
        assert!(c.tilt.abs() < 1e-9);
        let mid = frame(&mut s, &mut c, &mut a, 2150.0);
        assert!(mid > 0.0 && mid < 1.0 && c.tilt > 0.0 && c.tilt < 0.6);
        let end = frame(&mut s, &mut c, &mut a, 2000.0 + FLAT_TWEEN_MS);
        assert_eq!(end, 0.0);
        assert!((c.tilt - 0.6).abs() < 1e-12);
        // Settled: tilting by hand sticks.
        c.set_tilt(0.2);
        frame(&mut s, &mut c, &mut a, 3000.0);
        assert!((c.tilt - 0.2).abs() < 1e-12);
    }

    #[test]
    fn a_map_can_open_in_2d() {
        let mut c = camera();
        let mut a = Animations::new();
        let mut s = ModeSwitch::start_in_2d(&mut c, &mut a, 0.9);
        assert!(s.is_2d());
        assert_eq!(c.projection, Projection::TopDown);
        assert_eq!(a.flat(0.0), 1.0);
        assert!(!a.active(0.0));
        frame(&mut s, &mut c, &mut a, 10.0);
        assert_eq!(c.projection, Projection::TopDown);
        s.toggle(&mut c, &mut a, 100.0);
        frame(&mut s, &mut c, &mut a, 100.0 + FLAT_TWEEN_MS);
        assert_eq!(c.projection, Projection::Perspective);
        assert!((c.tilt - 0.9).abs() < 1e-12);
    }

    #[test]
    fn reduced_motion_cuts() {
        let (mut s, mut c, mut a) = (ModeSwitch::new(), camera(), Animations::new());
        a.set_reduced_motion(true);
        s.set_2d(true, &mut c, &mut a, 500.0);
        assert_eq!(c.projection, Projection::TopDown);
        assert_eq!(a.flat(500.0), 1.0);
        a.frame_drawn(500.0);
        assert!(!a.active(500.0));
        s.set_2d(false, &mut c, &mut a, 600.0);
        assert_eq!(c.projection, Projection::Perspective);
        assert_eq!(a.flat(600.0), 0.0);
        assert!((c.tilt - 0.6).abs() < 1e-12);
    }

    /// Turning back half-way runs back from where the switch is, in the
    /// share of the time already spent, and comes back to the first tilt.
    #[test]
    fn reversing_mid_way_returns_smoothly() {
        let (mut s, mut c, mut a) = (ModeSwitch::new(), camera(), Animations::new());
        s.set_2d(true, &mut c, &mut a, 0.0);
        let mid = frame(&mut s, &mut c, &mut a, 150.0);
        let tilt_mid = c.tilt;
        s.set_2d(false, &mut c, &mut a, 150.0);
        assert_eq!(a.flat(150.0), mid);
        assert!((c.tilt - tilt_mid).abs() < 1e-9);
        let end = 150.0 + FLAT_TWEEN_MS * f64::from(mid);
        frame(&mut s, &mut c, &mut a, end);
        assert_eq!(a.flat(end), 0.0);
        assert!((c.tilt - 0.6).abs() < 1e-12);
        assert_eq!(c.projection, Projection::Perspective);
        // Asking again for the mode in force does nothing.
        let before = (s, c);
        s.set_2d(false, &mut c, &mut a, end + 10.0);
        assert_eq!((s, c), before);
    }
}
