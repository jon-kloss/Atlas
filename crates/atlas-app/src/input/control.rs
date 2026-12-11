//! Forwarded events to camera moves (SDD 17.2, mouse and keyboard columns).
//!
//! | Input | Move |
//! | --- | --- |
//! | Drag (primary button) | move: the ground point under the pointer follows it |
//! | Wheel | zoom about the pointer |
//! | Right-drag | rotate |
//! | Shift + right-drag | tilt |
//! | Middle click | fit everything |
//! | Arrows, W A S D | move |
//! | + and - | zoom about the centre |
//! | Q and E | rotate |
//! | R and F | tilt up and down (as in the renderer's viewer) |
//! | Home | fit everything |
//!
//! Key repeats repeat the step. Touch gestures beyond what pointer events
//! give, picking and selection are later stories.

use atlas_render::MapCamera;
use glam::DVec2;

use super::message::{
    BUTTON_MIDDLE, BUTTON_PRIMARY, BUTTON_SECONDARY, InputMessage, Key, Kind, SHIFT,
};

/// Heading change per physical pixel of right-drag, radians.
pub const ROTATE_PER_PX: f64 = 0.005;
/// Tilt change per physical pixel of shift + right-drag, radians.
pub const TILT_PER_PX: f64 = 0.004;
/// Zoom factor per physical pixel of wheel delta: `exp(dy * this)`.
pub const ZOOM_PER_WHEEL_PX: f64 = 0.002;
/// One key press moves this share of the camera distance.
pub const KEY_PAN_SHARE: f64 = 0.05;
/// One `+` press divides the distance by this.
pub const KEY_ZOOM: f64 = 1.1;
/// One Q or E press, radians.
pub const KEY_ROTATE: f64 = 5.0 * std::f64::consts::PI / 180.0;
/// One R or F press, radians.
pub const KEY_TILT: f64 = 3.0 * std::f64::consts::PI / 180.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Pan,
    Rotate,
    Tilt,
}

impl Drag {
    /// The `MouseEvent.buttons` bit of the button that started it.
    const fn button_bit(self) -> u8 {
        match self {
            Self::Pan => 1,
            Self::Rotate | Self::Tilt => 2,
        }
    }
}

/// Pointer state between events, and the bounds Home fits to.
#[derive(Clone, Debug)]
pub struct CameraControl {
    drag: Option<Drag>,
    last: DVec2,
    min: DVec2,
    max: DVec2,
}

impl CameraControl {
    /// `min..max`: the city's ground bounds in cells, for Home and middle
    /// click.
    #[must_use]
    pub fn new(min: DVec2, max: DVec2) -> Self {
        Self {
            drag: None,
            last: DVec2::ZERO,
            min,
            max,
        }
    }

    /// Applies one event. Returns whether the camera may have changed.
    pub fn apply(&mut self, camera: &mut MapCamera, msg: &InputMessage) -> bool {
        let at = DVec2::new(f64::from(msg.x), f64::from(msg.y));
        match msg.kind {
            Kind::PointerDown => {
                if !at.is_finite() {
                    return false;
                }
                self.last = at;
                self.drag = match msg.button {
                    BUTTON_PRIMARY => Some(Drag::Pan),
                    BUTTON_SECONDARY if msg.has(SHIFT) => Some(Drag::Tilt),
                    BUTTON_SECONDARY => Some(Drag::Rotate),
                    BUTTON_MIDDLE => {
                        camera.fit(self.min, self.max);
                        return true;
                    }
                    _ => None,
                };
                false
            }
            Kind::PointerMove => {
                let Some(drag) = self.drag else {
                    return false;
                };
                // The release was missed (focus lost mid-drag, capture
                // lost): end the drag instead of panning on hover.
                if msg.buttons & drag.button_bit() == 0 {
                    self.drag = None;
                    return false;
                }
                if !at.is_finite() {
                    return false;
                }
                let from = std::mem::replace(&mut self.last, at);
                let d = at - from;
                match drag {
                    Drag::Pan => camera.pan_screen(from, at),
                    Drag::Rotate => camera.rotate(-d.x * ROTATE_PER_PX),
                    Drag::Tilt => camera.set_tilt(camera.tilt - d.y * TILT_PER_PX),
                }
                true
            }
            Kind::PointerUp | Kind::PointerCancel => {
                self.drag = None;
                false
            }
            Kind::Wheel => {
                let dy = f64::from(msg.dy);
                if !(at.is_finite() && dy.is_finite()) || dy == 0.0 {
                    return false;
                }
                camera.zoom_about(at, (dy * ZOOM_PER_WHEEL_PX).exp());
                true
            }
            Kind::KeyDown => self.key(camera, msg.key),
            Kind::KeyUp => false,
        }
    }

    fn key(&mut self, camera: &mut MapCamera, key: Key) -> bool {
        let step = camera.distance * KEY_PAN_SHARE;
        let centre = camera.viewport * 0.5;
        match key {
            Key::Up => camera.pan_view(0.0, step),
            Key::Down => camera.pan_view(0.0, -step),
            Key::Left => camera.pan_view(-step, 0.0),
            Key::Right => camera.pan_view(step, 0.0),
            Key::ZoomIn => camera.zoom_about(centre, 1.0 / KEY_ZOOM),
            Key::ZoomOut => camera.zoom_about(centre, KEY_ZOOM),
            Key::RotateLeft => camera.rotate(KEY_ROTATE),
            Key::RotateRight => camera.rotate(-KEY_ROTATE),
            Key::TiltUp => camera.set_tilt(camera.tilt + KEY_TILT),
            Key::TiltDown => camera.set_tilt(camera.tilt - KEY_TILT),
            Key::Home => camera.fit(self.min, self.max),
            Key::Other => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::*;
    use crate::input::message::{BUTTON_NONE, sample};
    use crate::input::queue::{Clock, InputQueue, Path, Stamped};

    const MIN: DVec2 = DVec2::ZERO;
    const MAX: DVec2 = DVec2::new(1000.0, 800.0);

    fn camera() -> MapCamera {
        let mut c = MapCamera::default();
        c.set_viewport(1280, 800);
        c.fit(MIN, MAX);
        c
    }

    fn pointer(kind: Kind, button: u8, x: f32, y: f32) -> InputMessage {
        let mut m = sample(kind, 0);
        m.button = button;
        // Moves carry the held button, as the page sends them.
        m.buttons = match (kind, button) {
            (Kind::PointerUp | Kind::PointerCancel, _) => 0,
            (Kind::PointerMove, _) => 3,
            (_, BUTTON_SECONDARY) => 2,
            (_, BUTTON_MIDDLE) => 4,
            _ => 1,
        };
        m.x = x;
        m.y = y;
        m
    }

    fn key(k: Key) -> InputMessage {
        let mut m = sample(Kind::KeyDown, 0);
        m.key = k;
        m
    }

    #[test]
    fn drag_keeps_the_ground_point_under_the_pointer() {
        let mut c = camera();
        let mut ctl = CameraControl::new(MIN, MAX);
        let grabbed = c.ground_point(DVec2::new(600.0, 500.0)).unwrap();
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerDown, BUTTON_PRIMARY, 600.0, 500.0),
        );
        for i in 1..=10 {
            let p = 600.0 + 10.0 * i as f32;
            assert!(ctl.apply(
                &mut c,
                &pointer(Kind::PointerMove, BUTTON_NONE, p, 500.0 - p / 10.0)
            ));
        }
        let under = c.ground_point(DVec2::new(700.0, 430.0)).unwrap();
        assert!((under - grabbed).length() < 1e-6, "{under} vs {grabbed}");
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerUp, BUTTON_PRIMARY, 700.0, 430.0),
        );
        let before = c;
        assert!(!ctl.apply(&mut c, &pointer(Kind::PointerMove, BUTTON_NONE, 10.0, 10.0)));
        assert_eq!(c, before, "moves without a button do nothing");
    }

    #[test]
    fn a_missed_release_ends_the_drag() {
        let mut c = camera();
        let mut ctl = CameraControl::new(MIN, MAX);
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerDown, BUTTON_PRIMARY, 600.0, 500.0),
        );
        let before = c;
        let mut hover = pointer(Kind::PointerMove, BUTTON_NONE, 700.0, 500.0);
        hover.buttons = 0;
        assert!(!ctl.apply(&mut c, &hover));
        assert_eq!(c, before);
        hover.buttons = 1;
        assert!(!ctl.apply(&mut c, &hover), "drag stays ended");
    }

    #[test]
    fn right_drag_rotates_and_shift_right_drag_tilts() {
        let mut c = camera();
        let mut ctl = CameraControl::new(MIN, MAX);
        let h0 = c.heading;
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerDown, BUTTON_SECONDARY, 100.0, 100.0),
        );
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerMove, BUTTON_NONE, 80.0, 100.0),
        );
        assert!((c.heading - (h0 + 20.0 * ROTATE_PER_PX)).abs() < 1e-12);
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerCancel, BUTTON_SECONDARY, 80.0, 100.0),
        );

        let t0 = c.tilt;
        let mut down = pointer(Kind::PointerDown, BUTTON_SECONDARY, 100.0, 100.0);
        down.flags = SHIFT;
        ctl.apply(&mut c, &down);
        ctl.apply(
            &mut c,
            &pointer(Kind::PointerMove, BUTTON_NONE, 100.0, 90.0),
        );
        assert!((c.tilt - (t0 + 10.0 * TILT_PER_PX)).abs() < 1e-12);
    }

    #[test]
    fn wheel_zooms_about_the_pointer() {
        let mut c = camera();
        let mut ctl = CameraControl::new(MIN, MAX);
        let at = DVec2::new(300.0, 600.0);
        let ground = c.ground_point(at).unwrap();
        let d0 = c.distance;
        let mut w = pointer(Kind::Wheel, BUTTON_NONE, 300.0, 600.0);
        w.dy = -100.0;
        assert!(ctl.apply(&mut c, &w));
        assert!(c.distance < d0, "wheel up zooms in");
        assert!((c.ground_point(at).unwrap() - ground).length() < 1e-6);
        w.dy = 100.0;
        ctl.apply(&mut c, &w);
        assert!((c.distance - d0).abs() < 1e-9);
        w.dy = f32::NAN;
        assert!(!ctl.apply(&mut c, &w));
    }

    #[test]
    fn keys_from_sdd_17_2() {
        let mut ctl = CameraControl::new(MIN, MAX);
        let base = camera();
        let moved = |k: Key| {
            let mut c = base;
            let mut ctl = CameraControl::new(MIN, MAX);
            assert!(ctl.apply(&mut c, &key(k)), "{k:?}");
            c
        };
        assert!(moved(Key::Up).target.y > base.target.y);
        assert!(moved(Key::Down).target.y < base.target.y);
        assert!(moved(Key::Left).target.x < base.target.x);
        assert!(moved(Key::Right).target.x > base.target.x);
        assert!(moved(Key::ZoomIn).distance < base.distance);
        assert!(moved(Key::ZoomOut).distance > base.distance);
        assert!((moved(Key::RotateLeft).heading - KEY_ROTATE).abs() < 1e-12);
        assert!(moved(Key::TiltUp).tilt > base.tilt);
        assert!(moved(Key::TiltDown).tilt < base.tilt);
        let mut c = base;
        c.target += DVec2::new(5000.0, 5000.0);
        assert!(ctl.apply(&mut c, &key(Key::Home)));
        assert_eq!(c.target, base.target);
        let mut c = base;
        assert!(!ctl.apply(&mut c, &key(Key::Other)));
        let mut up = key(Key::Up);
        up.kind = Kind::KeyUp;
        assert!(!ctl.apply(&mut c, &up));
        assert_eq!(c, base);
    }

    #[test]
    fn middle_click_fits_everything() {
        let mut c = camera();
        c.distance *= 7.0;
        let mut ctl = CameraControl::new(MIN, MAX);
        assert!(ctl.apply(&mut c, &pointer(Kind::PointerDown, BUTTON_MIDDLE, 1.0, 1.0)));
        assert_eq!(c, camera());
    }

    /// Acceptance test of #12: a 10,000-event burst pushed into the queue,
    /// from the main thread and from another thread, reaches the camera in
    /// order with nothing lost.
    #[test]
    fn burst_of_ten_thousand_is_applied_in_order_without_loss() {
        const N: u32 = 10_000;
        let q = Arc::new(InputQueue::new(Clock::new()));
        let mut c = camera();
        let mut ctl = CameraControl::new(MIN, MAX);
        let h0 = c.heading;
        let rotate = |seq| {
            let mut m = key(Key::RotateRight);
            m.seq = seq;
            m
        };
        // Half from another thread (staged), half on the main thread, in
        // two ordered blocks so the expected order is defined.
        let q2 = q.clone();
        thread::spawn(move || {
            for seq in 0..N / 2 {
                let _ = q2.push(rotate(seq), Path::WebSocket);
            }
        })
        .join()
        .unwrap();
        q.promote();
        for seq in N / 2..N {
            let _ = q.push(rotate(seq), Path::Fetch);
        }
        let mut out: Vec<Stamped> = Vec::new();
        q.drain(&mut out);
        assert_eq!(out.len(), N as usize, "no event lost");
        for (i, s) in out.iter().enumerate() {
            assert_eq!(s.msg.seq, i as u32, "in order");
            ctl.apply(&mut c, &s.msg);
        }
        let expected = (h0 - f64::from(N) * KEY_ROTATE).rem_euclid(std::f64::consts::TAU);
        let diff = (c.heading - expected).abs();
        assert!(
            diff < 1e-6 || (std::f64::consts::TAU - diff) < 1e-6,
            "{diff}"
        );
        q.drain(&mut out);
        assert!(out.is_empty());
    }
}
