//! Forwarded records to the map's one input controller.
//!
//! Both layouts move the camera through `native_input::MapController` (SDD
//! 17.2 controls, #13): in docked layout it reads native window events, in
//! overlay layout it reads what the page forwarded (#12). This module turns
//! one forwarded record into the same [`MapInput`] events a native window
//! would have produced, so the two paths cannot drift apart.

use glam::DVec2;

use crate::native_input::{Button, Dir, MapInput, MapKey};

use super::message::{
    ALT, BUTTON_BACK, BUTTON_FORWARD, BUTTON_MIDDLE, BUTTON_PRIMARY, BUTTON_SECONDARY, CTRL,
    InputMessage, Key, Kind, META, REPEAT, SHIFT, WHEEL_PAN, WHEEL_PINCH,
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
        Key::Up => MapKey::Arrow(Dir::Up),
        Key::Down => MapKey::Arrow(Dir::Down),
        Key::Left => MapKey::Arrow(Dir::Left),
        Key::Right => MapKey::Arrow(Dir::Right),
        Key::PanUp => MapKey::Up,
        Key::PanDown => MapKey::Down,
        Key::PanLeft => MapKey::Left,
        Key::PanRight => MapKey::Right,
        Key::ZoomIn => MapKey::ZoomIn,
        Key::ZoomOut => MapKey::ZoomOut,
        Key::RotateLeft => MapKey::RotateLeft,
        Key::RotateRight => MapKey::RotateRight,
        Key::TiltUp => MapKey::TiltUp,
        Key::TiltDown => MapKey::TiltDown,
        Key::Home => MapKey::Fit,
        Key::Enter => MapKey::Select,
        Key::Backspace => MapKey::Up1,
        Key::Escape => MapKey::Clear,
        Key::Tab => MapKey::FocusNext,
        Key::Toggle2d => MapKey::Toggle2d,
        Key::Other => return None,
    })
}

/// The map key a forwarded key press stands for, with its modifiers
/// (`SHIFT`, `CTRL`, `ALT`, `META` flags): Alt alone with Left or Right is
/// a step through history, decoded before the rule that a shortcut
/// modifier keeps keys off the map (#132); Shift+Tab is focus traversal
/// backwards, never the map's.
#[must_use]
pub fn key_with_modifiers(
    key: MapKey,
    shift: bool,
    ctrl: bool,
    alt: bool,
    meta: bool,
) -> Option<MapKey> {
    let alt_only = alt && !shift && !ctrl && !meta;
    Some(match key {
        MapKey::Arrow(Dir::Left) if alt_only => MapKey::Back,
        MapKey::Arrow(Dir::Right) if alt_only => MapKey::Forward,
        // Shift+Tab is traversal backwards; Shift+2 types a character.
        MapKey::FocusNext | MapKey::Toggle2d if shift => return None,
        k => k,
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
            let (dx, dy) = (f64::from(msg.dx), f64::from(msg.dy));
            let p = DVec2::new(x, y);
            match msg.button {
                // A trackpad's two-finger scroll (#133): the content moves
                // the way a scrolled page does; with Shift, it tilts
                // (Shift may turn vertical scroll sideways: either axis).
                WHEEL_PAN if msg.has(SHIFT) => {
                    let d = if dy == 0.0 { dx } else { dy };
                    out.push(MapInput::TiltPixels(d));
                }
                WHEEL_PAN => out.push(MapInput::PanPixels {
                    dx: -dx,
                    dy: -dy,
                    at: p,
                }),
                // Pinch or Ctrl + scroll: up (negative dy) zooms in.
                WHEEL_PINCH => out.push(MapInput::PinchPixels { dy, at: p }),
                // A mouse wheel. The page's dy grows downwards; MapInput's
                // wheel is positive upwards (zoom in).
                _ => out.push(MapInput::WheelPixels(-dy)),
            }
        }
        // Touch gestures (#133): no pointer move, a finger has no hover.
        Kind::GesturePan if at => out.push(MapInput::PanPixels {
            dx: f64::from(msg.dx),
            dy: f64::from(msg.dy),
            at: DVec2::new(x, y),
        }),
        Kind::GesturePinch if at => out.push(MapInput::Pinch {
            scale: f64::from(msg.value),
            at: DVec2::new(x, y),
        }),
        Kind::GestureTwist if at => out.push(MapInput::Twist {
            radians: f64::from(msg.value),
            at: DVec2::new(x, y),
        }),
        Kind::GestureTilt => out.push(MapInput::TiltPixels(f64::from(msg.dy))),
        Kind::Tap if at => out.push(MapInput::Tap {
            fingers: msg.button,
            at: DVec2::new(x, y),
            double: msg.value == 1.0,
        }),
        Kind::GesturePan | Kind::GesturePinch | Kind::GestureTwist | Kind::Tap => {}
        Kind::KeyDown => {
            let key = map_key(msg.key).and_then(|k| {
                key_with_modifiers(
                    k,
                    msg.has(SHIFT),
                    msg.has(CTRL),
                    msg.has(ALT),
                    msg.has(META),
                )
            });
            // Enter, Backspace, Esc, Tab, 2 and the history keys act on the
            // first press only; movement keys repeat.
            if let Some(key) = key.filter(|k| !(k.once() && msg.has(REPEAT))) {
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
            (Key::Up, MapKey::Arrow(Dir::Up)),
            (Key::PanUp, MapKey::Up),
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

    fn key(k: Key, flags: u8) -> InputMessage {
        let mut m = sample(Kind::KeyDown, 0);
        m.key = k;
        m.flags = flags;
        m
    }

    #[test]
    fn every_key_maps_to_its_map_key() {
        use crate::input::message::ALT;
        let want = [
            (Key::Up, MapKey::Arrow(Dir::Up)),
            (Key::Down, MapKey::Arrow(Dir::Down)),
            (Key::Left, MapKey::Arrow(Dir::Left)),
            (Key::Right, MapKey::Arrow(Dir::Right)),
            (Key::ZoomIn, MapKey::ZoomIn),
            (Key::ZoomOut, MapKey::ZoomOut),
            (Key::RotateLeft, MapKey::RotateLeft),
            (Key::RotateRight, MapKey::RotateRight),
            (Key::TiltUp, MapKey::TiltUp),
            (Key::TiltDown, MapKey::TiltDown),
            (Key::Home, MapKey::Fit),
            (Key::Enter, MapKey::Select),
            (Key::Backspace, MapKey::Up1),
            (Key::Escape, MapKey::Clear),
            (Key::Tab, MapKey::FocusNext),
            (Key::Toggle2d, MapKey::Toggle2d),
            (Key::PanUp, MapKey::Up),
            (Key::PanDown, MapKey::Down),
            (Key::PanLeft, MapKey::Left),
            (Key::PanRight, MapKey::Right),
        ];
        assert_eq!(want.len(), Key::ALL.len());
        for (k, mk) in want {
            assert_eq!(
                map_inputs(&key(k, 0)).last(),
                Some(&MapInput::Key(mk)),
                "{k:?}"
            );
        }
        // Alt alone with an arrow walks the history; Alt with A or D, or
        // Ctrl+Alt+Left, is a shortcut the map leaves alone.
        assert_eq!(
            map_inputs(&key(Key::Left, ALT)).last(),
            Some(&MapInput::Key(MapKey::Back))
        );
        assert_eq!(
            map_inputs(&key(Key::Right, ALT)).last(),
            Some(&MapInput::Key(MapKey::Forward))
        );
        assert_eq!(
            map_inputs(&key(Key::PanLeft, ALT)).last(),
            Some(&MapInput::Key(MapKey::Left))
        );
        assert_eq!(
            map_inputs(&key(Key::Left, ALT | CTRL)).last(),
            Some(&MapInput::Key(MapKey::Arrow(Dir::Left)))
        );
        // Shift+Tab is focus traversal backwards and Shift+2 a character:
        // never the map's. Shift+Alt+Left is no history step.
        assert_eq!(map_inputs(&key(Key::Tab, SHIFT)).len(), 1);
        assert_eq!(map_inputs(&key(Key::Toggle2d, SHIFT)).len(), 1);
        assert_eq!(
            map_inputs(&key(Key::Left, ALT | SHIFT)).last(),
            Some(&MapInput::Key(MapKey::Arrow(Dir::Left)))
        );
    }

    #[test]
    fn one_shot_keys_ignore_repeats_and_movement_keys_repeat() {
        use crate::input::message::{ALT, REPEAT};
        for k in [
            Key::Enter,
            Key::Backspace,
            Key::Escape,
            Key::Tab,
            Key::Toggle2d,
        ] {
            assert_eq!(map_inputs(&key(k, REPEAT)).len(), 1, "{k:?} repeat dropped");
            assert_eq!(map_inputs(&key(k, 0)).len(), 2, "{k:?} first press acts");
        }
        assert_eq!(map_inputs(&key(Key::Left, ALT | REPEAT)).len(), 1);
        for k in [
            Key::Up,
            Key::PanUp,
            Key::ZoomIn,
            Key::RotateLeft,
            Key::TiltUp,
        ] {
            assert_eq!(map_inputs(&key(k, REPEAT)).len(), 2, "{k:?} repeats");
        }
    }

    #[test]
    fn forwarded_keys_drive_the_controller_like_native_ones() {
        use crate::input::message::ALT;
        use crate::native_input::{KeyAction, NavKey};
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let mut seen = Vec::new();
        for m in [
            key(Key::Tab, 0),
            key(Key::Right, 0),
            key(Key::Enter, 0),
            key(Key::Enter, 0),
            key(Key::Backspace, 0),
            key(Key::Toggle2d, 0),
            key(Key::Escape, 0),
            key(Key::Escape, 0),
            key(Key::Left, ALT),
            key(Key::Right, ALT),
        ] {
            for i in map_inputs(&m) {
                let a = ctl.apply(i, &mut cam, FULL, 0.0);
                if a.key.is_some() || a.nav.is_some() {
                    seen.push((a.key, a.nav));
                }
            }
        }
        use crate::native_input::Dir as D;
        assert_eq!(
            seen,
            vec![
                (Some(KeyAction::FocusNext), None),
                (Some(KeyAction::Move(D::Right)), None),
                (Some(KeyAction::Select), None),
                (Some(KeyAction::Select), None),
                (Some(KeyAction::Up1), None),
                (Some(KeyAction::Toggle2d), None),
                (Some(KeyAction::Clear), None),
                (Some(KeyAction::Clear), None),
                (None, Some(NavKey::Back)),
                (None, Some(NavKey::Forward)),
            ]
        );
    }

    // Wheel classes and touch gestures (#133).

    fn wheel(class: u8, flags: u8, dx: f32, dy: f32) -> InputMessage {
        let mut m = sample(Kind::Wheel, 0);
        m.button = class;
        m.flags = flags;
        m.x = 640.0;
        m.y = 400.0;
        m.dx = dx;
        m.dy = dy;
        m
    }

    fn last(msg: &InputMessage) -> MapInput {
        *map_inputs(msg).last().unwrap()
    }

    #[test]
    fn wheel_classes_zoom_pan_tilt_and_pinch() {
        use crate::input::message::{WHEEL_PAN, WHEEL_PINCH, WHEEL_ZOOM};
        let at = DVec2::new(640.0, 400.0);
        assert_eq!(
            last(&wheel(WHEEL_ZOOM, 0, 0.0, 100.0)),
            MapInput::WheelPixels(-100.0)
        );
        // Scrolling down moves the content up, as a page does.
        assert_eq!(
            last(&wheel(WHEEL_PAN, 0, 3.0, 8.0)),
            MapInput::PanPixels {
                dx: -3.0,
                dy: -8.0,
                at
            }
        );
        assert_eq!(
            last(&wheel(WHEEL_PAN, SHIFT, 0.0, 8.0)),
            MapInput::TiltPixels(8.0)
        );
        // Shift turned the scroll sideways.
        assert_eq!(
            last(&wheel(WHEEL_PAN, SHIFT, 6.0, 0.0)),
            MapInput::TiltPixels(6.0)
        );
        assert_eq!(
            last(&wheel(WHEEL_PINCH, CTRL, 0.0, -4.0)),
            MapInput::PinchPixels { dy: -4.0, at }
        );
        // An unknown class zooms like a mouse wheel.
        assert_eq!(last(&wheel(7, 0, 0.0, 10.0)), MapInput::WheelPixels(-10.0));
    }

    #[test]
    fn gesture_records_become_map_inputs_without_a_pointer_move() {
        let at = DVec2::new(640.0, 400.0);
        let rec = |kind, button, dx, dy, value| {
            let mut m = sample(kind, 0);
            m.button = button;
            m.x = 640.0;
            m.y = 400.0;
            m.dx = dx;
            m.dy = dy;
            m.value = value;
            m
        };
        let cases = [
            (
                rec(Kind::GesturePan, BUTTON_NONE, 5.0, -2.0, 0.0),
                MapInput::PanPixels {
                    dx: 5.0,
                    dy: -2.0,
                    at,
                },
            ),
            (
                rec(Kind::GesturePinch, BUTTON_NONE, 0.0, 0.0, 1.25),
                MapInput::Pinch { scale: 1.25, at },
            ),
            (
                rec(Kind::GestureTwist, BUTTON_NONE, 0.0, 0.0, -0.5),
                MapInput::Twist { radians: -0.5, at },
            ),
            (
                rec(Kind::GestureTilt, BUTTON_NONE, 0.0, 12.0, 0.0),
                MapInput::TiltPixels(12.0),
            ),
            (
                rec(Kind::Tap, 2, 0.0, 0.0, 0.0),
                MapInput::Tap {
                    fingers: 2,
                    at,
                    double: false,
                },
            ),
            (
                rec(Kind::Tap, 1, 0.0, 0.0, 1.0),
                MapInput::Tap {
                    fingers: 1,
                    at,
                    double: true,
                },
            ),
        ];
        for (msg, want) in cases {
            let got = map_inputs(&msg);
            // Modifiers, then the gesture: a finger has no hover.
            assert_eq!(got.len(), 2, "{:?}", msg.kind);
            assert_eq!(got[1], want, "{:?}", msg.kind);
        }
        // Without a place, a placed gesture does nothing.
        let mut m = rec(Kind::Tap, 1, 0.0, 0.0, 0.0);
        m.x = f32::NAN;
        assert_eq!(map_inputs(&m).len(), 1);
    }

    #[test]
    fn a_touch_sequence_drives_the_controller() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let d = cam.distance;
        let mut pinch = sample(Kind::GesturePinch, 0);
        pinch.x = 640.0;
        pinch.y = 400.0;
        pinch.value = 2.0;
        assert!(apply(&mut ctl, &mut cam, &pinch));
        assert!((cam.distance - d / 2.0).abs() < 1e-9);
        let mut tap = sample(Kind::Tap, 1);
        tap.button = 3;
        tap.x = 640.0;
        tap.y = 400.0;
        let fit = map_inputs(&tap)
            .into_iter()
            .any(|i| ctl.apply(i, &mut cam, FULL, 0.0).fit);
        assert!(fit, "three fingers fit everything");
    }
}
