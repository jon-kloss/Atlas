//! Forwarded records to the map's one input controller.
//!
//! Both layouts move the camera through `native_input::MapController` (SDD
//! 17.2 controls, #13): in docked layout it reads native window events, in
//! overlay layout it reads what the page forwarded (#12). This module turns
//! one forwarded record into the same [`MapInput`] events a native window
//! would have produced, so the two paths cannot drift apart.

use crate::native_input::{Button, MapInput, MapKey};

use super::message::{
    ALT, BUTTON_BACK, BUTTON_FORWARD, BUTTON_MIDDLE, BUTTON_PRIMARY, BUTTON_SECONDARY, CTRL,
    InputMessage, Key, Kind, META, SHIFT,
};

/// `MouseEvent.buttons` bits.
const HELD_PRIMARY: u8 = 1;
const HELD_SECONDARY: u8 = 2;

fn button(b: u8) -> Option<Button> {
    match b {
        BUTTON_PRIMARY => Some(Button::Left),
        BUTTON_SECONDARY => Some(Button::Right),
        BUTTON_MIDDLE => Some(Button::Middle),
        BUTTON_BACK => Some(Button::Back),
        BUTTON_FORWARD => Some(Button::Forward),
        _ => None,
    }
}

fn map_key(k: Key) -> Option<MapKey> {
    Some(match k {
        Key::Up => MapKey::Up,
        Key::Down => MapKey::Down,
        Key::Left => MapKey::Left,
        Key::Right => MapKey::Right,
        Key::ZoomIn => MapKey::ZoomIn,
        Key::ZoomOut => MapKey::ZoomOut,
        Key::RotateLeft => MapKey::RotateLeft,
        Key::RotateRight => MapKey::RotateRight,
        Key::TiltUp => MapKey::TiltUp,
        Key::TiltDown => MapKey::TiltDown,
        Key::Home => MapKey::Fit,
        Key::Other => return None,
    })
}

/// The [`MapInput`] events one forwarded record stands for, in order. At
/// most four.
#[must_use]
pub fn map_inputs(msg: &InputMessage) -> Vec<MapInput> {
    let mut out = Vec::with_capacity(4);
    out.push(MapInput::Modifiers {
        shift: msg.has(SHIFT),
        shortcut: msg.has(CTRL) || msg.has(ALT) || msg.has(META),
    });
    let (x, y) = (f64::from(msg.x), f64::from(msg.y));
    let at = x.is_finite() && y.is_finite();
    match msg.kind {
        Kind::PointerDown | Kind::PointerUp => {
            if at {
                out.push(MapInput::PointerMoved { x, y });
            }
            if let Some(button) = button(msg.button) {
                out.push(MapInput::Button {
                    button,
                    pressed: msg.kind == Kind::PointerDown,
                });
            }
        }
        Kind::PointerMove => {
            // A release the page never saw (focus lost mid-drag): a move
            // without the button held ends that button's drag first.
            for (bit, button) in [
                (HELD_PRIMARY, Button::Left),
                (HELD_SECONDARY, Button::Right),
            ] {
                if msg.buttons & bit == 0 {
                    // Never a click: the page did not see a release here.
                    out.push(MapInput::ButtonLost(button));
                }
            }
            if at {
                out.push(MapInput::PointerMoved { x, y });
            }
        }
        Kind::PointerCancel => out.push(MapInput::FocusLost),
        Kind::PointerLeave => out.push(MapInput::PointerLeft),
        Kind::Wheel => {
            if at {
                out.push(MapInput::PointerMoved { x, y });
            }
            // The page's dy grows downwards; MapInput's wheel is positive
            // upwards (zoom in).
            out.push(MapInput::WheelPixels(-f64::from(msg.dy)));
        }
        Kind::KeyDown => {
            if let Some(key) = map_key(msg.key) {
                out.push(MapInput::Key(key));
            }
        }
        Kind::KeyUp => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use atlas_render::MapCamera;
    use glam::DVec2;

    use super::*;
    use crate::input::message::{BUTTON_NONE, sample};
    use crate::input::queue::{Clock, InputQueue, Path, Stamped};
    use crate::layout::PxRect;
    use crate::native_input::{KEY_ROTATE, MapController};

    const FULL: PxRect = PxRect {
        x: 0,
        y: 0,
        width: 1280,
        height: 800,
    };

    fn camera() -> MapCamera {
        let mut c = MapCamera::default();
        c.set_viewport(1280, 800);
        c.fit(DVec2::ZERO, DVec2::new(1000.0, 800.0));
        c
    }

    fn pointer(kind: Kind, button: u8, buttons: u8, x: f32, y: f32) -> InputMessage {
        let mut m = sample(kind, 0);
        m.button = button;
        m.buttons = buttons;
        m.x = x;
        m.y = y;
        m
    }

    fn apply(ctl: &mut MapController, cam: &mut MapCamera, msg: &InputMessage) -> bool {
        let mut moved = false;
        for i in map_inputs(msg) {
            let a = ctl.apply(i, cam, FULL, 0.0);
            moved |= a.moved || a.fit;
        }
        moved
    }

    #[test]
    fn drag_pans_like_the_native_path() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let grabbed = cam.ground_point(DVec2::new(600.0, 500.0)).unwrap();
        apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerDown, BUTTON_PRIMARY, 1, 600.0, 500.0),
        );
        assert!(apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerMove, BUTTON_NONE, 1, 700.0, 450.0)
        ));
        let under = cam.ground_point(DVec2::new(700.0, 450.0)).unwrap();
        assert!((under - grabbed).length() < 1e-6);
        apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerUp, BUTTON_PRIMARY, 0, 700.0, 450.0),
        );
        let before = cam;
        assert!(!apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerMove, BUTTON_NONE, 0, 10.0, 10.0)
        ));
        assert_eq!(cam, before, "a hover moves nothing");
    }

    #[test]
    fn a_missed_release_ends_the_drag() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerDown, BUTTON_SECONDARY, 2, 600.0, 500.0),
        );
        let before = cam;
        assert!(!apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerMove, BUTTON_NONE, 0, 700.0, 500.0)
        ));
        assert_eq!(cam, before);
    }

    #[test]
    fn a_missed_left_release_is_never_a_click() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let mut clicks = Vec::new();
        for m in [
            pointer(Kind::PointerDown, BUTTON_PRIMARY, 1, 600.0, 500.0),
            pointer(Kind::PointerMove, BUTTON_NONE, 0, 601.0, 500.0),
            pointer(Kind::PointerUp, BUTTON_PRIMARY, 0, 601.0, 500.0),
        ] {
            for i in map_inputs(&m) {
                clicks.extend(ctl.apply(i, &mut cam, FULL, 0.0).click);
            }
        }
        assert!(clicks.is_empty(), "{clicks:?}");
        assert!(!ctl.held());
    }

    #[test]
    fn leaving_the_surface_ends_the_hover() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerMove, BUTTON_NONE, 0, 600.0, 500.0),
        );
        assert!(ctl.hover_point(FULL).is_some());
        apply(
            &mut ctl,
            &mut cam,
            &pointer(Kind::PointerLeave, BUTTON_NONE, 0, 0.0, 0.0),
        );
        assert_eq!(ctl.hover_point(FULL), None);
    }

    #[test]
    fn wheel_up_zooms_in_and_keys_map_one_to_one() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let d0 = cam.distance;
        let mut w = pointer(Kind::Wheel, BUTTON_NONE, 0, 640.0, 400.0);
        w.dy = -40.0;
        assert!(apply(&mut ctl, &mut cam, &w));
        assert!(cam.distance < d0);
        for (k, mk) in [
            (Key::Up, MapKey::Up),
            (Key::ZoomOut, MapKey::ZoomOut),
            (Key::RotateLeft, MapKey::RotateLeft),
            (Key::TiltDown, MapKey::TiltDown),
            (Key::Home, MapKey::Fit),
        ] {
            let mut m = sample(Kind::KeyDown, 0);
            m.key = k;
            assert_eq!(map_inputs(&m).last(), Some(&MapInput::Key(mk)));
        }
        let mut m = sample(Kind::KeyDown, 0);
        m.key = Key::Other;
        assert_eq!(map_inputs(&m).len(), 1, "modifiers only");
        m.kind = Kind::KeyUp;
        m.key = Key::Up;
        assert_eq!(map_inputs(&m).len(), 1);
        // A shortcut never moves the map, as on the native path.
        let mut m = sample(Kind::KeyDown, 0);
        m.key = Key::Up;
        m.flags = CTRL;
        let before = cam;
        assert!(!apply(&mut ctl, &mut cam, &m));
        assert_eq!(cam, before);
    }

    /// Acceptance test of #12: a 10,000-event burst pushed into the queue,
    /// from the main thread and from another thread, reaches the camera in
    /// order with nothing lost.
    #[test]
    fn burst_of_ten_thousand_is_applied_in_order_without_loss() {
        const N: u32 = 10_000;
        let q = Arc::new(InputQueue::new(Clock::new()));
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let h0 = cam.heading;
        let rotate = |seq| {
            let mut m = sample(Kind::KeyDown, seq);
            m.key = Key::RotateRight;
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
            assert!(apply(&mut ctl, &mut cam, &s.msg));
        }
        let expected = (h0 + f64::from(N) * KEY_ROTATE).rem_euclid(std::f64::consts::TAU);
        let diff = (cam.heading - expected).abs();
        assert!(
            diff < 1e-6 || (std::f64::consts::TAU - diff) < 1e-6,
            "{diff}"
        );
        q.drain(&mut out);
        assert!(out.is_empty());
    }

    /// Every click and history step the forwarded records produce, applied
    /// at `t` ms each.
    fn clicks(
        ctl: &mut MapController,
        cam: &mut MapCamera,
        msgs: &[(InputMessage, f64)],
    ) -> Vec<(
        Option<crate::native_input::Click>,
        Option<crate::native_input::NavKey>,
    )> {
        let mut out = Vec::new();
        for (m, t) in msgs {
            for i in map_inputs(m) {
                let a = ctl.apply(i, cam, FULL, *t);
                if a.click.is_some() || a.nav.is_some() {
                    out.push((a.click, a.nav));
                }
            }
        }
        out
    }

    #[test]
    fn forwarded_clicks_and_side_buttons_use_the_native_logic() {
        use crate::native_input::{Click, NavKey};
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let down = |x| (pointer(Kind::PointerDown, BUTTON_PRIMARY, 1, x, 500.0), 0.0);
        let up = |x, t| (pointer(Kind::PointerUp, BUTTON_PRIMARY, 0, x, 500.0), t);
        let mut seq = vec![down(600.0), up(602.0, 10.0)];
        let (d2, _) = down(603.0);
        seq.push((d2, 200.0));
        seq.push(up(603.0, 210.0));
        seq.push((
            pointer(Kind::PointerDown, BUTTON_BACK, 8, 603.0, 500.0),
            300.0,
        ));
        seq.push((
            pointer(Kind::PointerUp, BUTTON_BACK, 0, 603.0, 500.0),
            310.0,
        ));
        seq.push((
            pointer(Kind::PointerDown, BUTTON_FORWARD, 16, 603.0, 500.0),
            400.0,
        ));
        let got = clicks(&mut ctl, &mut cam, &seq);

        // The same gestures as native events give the same result.
        let (mut native, mut cam2) = (MapController::default(), camera());
        let mut want = Vec::new();
        let native_seq = [
            (MapInput::PointerMoved { x: 600.0, y: 500.0 }, 0.0),
            (
                MapInput::Button {
                    button: Button::Left,
                    pressed: true,
                },
                0.0,
            ),
            (MapInput::PointerMoved { x: 602.0, y: 500.0 }, 10.0),
            (
                MapInput::Button {
                    button: Button::Left,
                    pressed: false,
                },
                10.0,
            ),
            (MapInput::PointerMoved { x: 603.0, y: 500.0 }, 200.0),
            (
                MapInput::Button {
                    button: Button::Left,
                    pressed: true,
                },
                200.0,
            ),
            (
                MapInput::Button {
                    button: Button::Left,
                    pressed: false,
                },
                210.0,
            ),
            (
                MapInput::Button {
                    button: Button::Back,
                    pressed: true,
                },
                300.0,
            ),
            (
                MapInput::Button {
                    button: Button::Back,
                    pressed: false,
                },
                310.0,
            ),
            (
                MapInput::Button {
                    button: Button::Forward,
                    pressed: true,
                },
                400.0,
            ),
        ];
        for (i, t) in native_seq {
            let a = native.apply(i, &mut cam2, FULL, t);
            if a.click.is_some() || a.nav.is_some() {
                want.push((a.click, a.nav));
            }
        }
        assert_eq!(
            want,
            vec![
                (
                    Some(Click {
                        at: DVec2::new(600.0, 500.0),
                        double: false
                    }),
                    None
                ),
                (
                    Some(Click {
                        at: DVec2::new(603.0, 500.0),
                        double: true
                    }),
                    None
                ),
                (None, Some(NavKey::Back)),
                (None, Some(NavKey::Forward)),
            ]
        );
        assert_eq!(got, want);
    }
}
