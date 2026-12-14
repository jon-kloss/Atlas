//! Reads native pointer, wheel and key events for the docked map.
//!
//! Tauri's own `WindowEvent` carries no mouse or keyboard events, so this
//! is a `tauri_runtime_wry` plugin (added with `App::wry_plugin`, behind
//! Tauri's `unstable` feature) that sees tao's raw window events before
//! Tauri handles them. It turns the ones the map uses into [`MapInput`] and
//! sends them to the render loop; it never consumes an event.
//!
//! Over a webview the webview gets the events (a WKWebView on macOS, the
//! WebView2 child window on Windows), so what arrives here comes from the
//! parts of the window no webview covers: in docked layout, the map.
//!
//! Wheel events are read as the page reads them (`classifyWheel` in
//! `ui/src/input/gesture.ts`, SDD 17.2, #401): a mouse wheel zooms, a
//! trackpad's two-finger scroll pans (tilts with Shift), and a trackpad
//! scroll with Ctrl is a pinch. tao 0.38 gives no device kind, so
//! [`classify_wheel_on`] tells them apart by what each system sends.

use std::sync::mpsc::Sender;

use glam::DVec2;
use tauri::EventLoopMessage;
use tauri_runtime_wry::tao::event::{
    ElementState, Event, MouseButton, MouseScrollDelta, WindowEvent,
};
use tauri_runtime_wry::tao::event_loop::{ControlFlow, EventLoopProxy, EventLoopWindowTarget};
use tauri_runtime_wry::tao::keyboard::{KeyCode, ModifiersState};
use tauri_runtime_wry::{
    Context, EventLoopIterationContext, Message, Plugin, PluginBuilder, WebContextStore,
};

use crate::input::control::key_with_modifiers;
use crate::native_input::{Button, Dir, MapInput, MapKey, PIXELS_PER_LINE};

/// Builds the plugin with the sending end of the render loop's input
/// channel.
pub struct InputPluginBuilder {
    tx: Sender<MapInput>,
}

impl InputPluginBuilder {
    #[must_use]
    pub fn new(tx: Sender<MapInput>) -> Self {
        Self { tx }
    }
}

pub struct InputPlugin {
    tx: Sender<MapInput>,
    /// The modifiers held, for Alt+Left and Alt+Right (#132) and the
    /// wheel's reading (#401).
    mods: ModifiersState,
    /// The pointer's last position in the window (physical pixels): where
    /// a trackpad pan or pinch acts.
    pointer: Option<DVec2>,
}

impl PluginBuilder<EventLoopMessage> for InputPluginBuilder {
    type Plugin = InputPlugin;

    fn build(self, _context: Context<EventLoopMessage>) -> Self::Plugin {
        InputPlugin {
            tx: self.tx,
            mods: ModifiersState::empty(),
            pointer: None,
        }
    }
}

impl Plugin<EventLoopMessage> for InputPlugin {
    fn on_event(
        &mut self,
        event: &Event<Message<EventLoopMessage>>,
        _event_loop: &EventLoopWindowTarget<Message<EventLoopMessage>>,
        _proxy: &EventLoopProxy<Message<EventLoopMessage>>,
        _control_flow: &mut ControlFlow,
        _context: EventLoopIterationContext<'_, EventLoopMessage>,
        _web_context: &WebContextStore,
    ) -> bool {
        if let Event::WindowEvent { event, .. } = event
            && let Some(input) = map_input(event, &mut self.mods, &mut self.pointer)
        {
            // The receiver goes away when the window closes; nothing to do.
            let _ = self.tx.send(input);
        }
        // Never stop Tauri from handling the event.
        false
    }
}

fn map_input(
    event: &WindowEvent<'_>,
    mods: &mut ModifiersState,
    pointer: &mut Option<DVec2>,
) -> Option<MapInput> {
    match event {
        WindowEvent::CursorMoved { position, .. } => {
            *pointer = Some(DVec2::new(position.x, position.y));
            Some(MapInput::PointerMoved {
                x: position.x,
                y: position.y,
            })
        }
        WindowEvent::CursorLeft { .. } => {
            *pointer = None;
            Some(MapInput::PointerLeft)
        }
        WindowEvent::MouseInput { state, button, .. } => {
            let button = match button {
                MouseButton::Left => Button::Left,
                MouseButton::Right => Button::Right,
                MouseButton::Middle => Button::Middle,
                MouseButton::Other(n) => side_button(*n)?,
                _ => return None,
            };
            Some(MapInput::Button {
                button,
                pressed: *state == ElementState::Pressed,
            })
        }
        WindowEvent::MouseWheel { delta, .. } => {
            let delta = match delta {
                MouseScrollDelta::LineDelta(x, y) => Wheel::Lines(f64::from(*x), f64::from(*y)),
                MouseScrollDelta::PixelDelta(p) => Wheel::Pixels(p.x, p.y),
                _ => return None,
            };
            wheel_input(std::env::consts::OS, delta, *mods, *pointer)
        }
        WindowEvent::ModifiersChanged(m) => {
            *mods = *m;
            Some(MapInput::Modifiers {
                shift: m.shift_key(),
                shortcut: m.control_key() || m.alt_key() || m.super_key(),
            })
        }
        WindowEvent::Focused(false) => {
            *mods = ModifiersState::empty();
            Some(MapInput::FocusLost)
        }
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            key_input(event.physical_key, event.repeat, *mods)
        }
        _ => None,
    }
}

/// A tao wheel delta: positive `x` scrolls right and positive `y` scrolls
/// up (away from the user), as the tao docs give it, except that tao 0.38's
/// GTK backend negates GDK's `x` too, so on Linux positive `x` scrolls left
/// ([`wheel_input`] turns it back).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// `LineDelta`: a mouse wheel on macOS; every wheel on Windows and
    /// Linux, where a notch is a whole number of lines and a touchpad's
    /// small deltas are fractions.
    Lines(f64, f64),
    /// `PixelDelta` (physical pixels): macOS precise scrolling, which is a
    /// trackpad or a Magic Mouse (`hasPreciseScrollingDeltas`).
    Pixels(f64, f64),
}

/// What a wheel event does on the map (SDD 17.2), as `WheelClassName` in
/// the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelClass {
    /// A mouse wheel's notch: zoom, with or without Ctrl.
    Zoom,
    /// A trackpad scroll with Ctrl, or a trackpad pinch the system sends as
    /// a Ctrl wheel (Windows precision touchpads): zoom smoothly.
    Pinch,
    /// A trackpad's two-finger scroll: pan, or tilt with Shift.
    Pan,
}

/// The least whole number of lines a Windows or Linux `LineDelta` needs
/// to read as a mouse notch ([`classify_wheel_on`]).
pub const NOTCH_MIN_LINES: f64 = 1.5;

/// [`WheelClass`] of `delta` on the system `os` (`std::env::consts::OS`).
///
/// From tao 0.38's source: macOS sends `PixelDelta` when the event has
/// precise deltas (trackpad, Magic Mouse) and `LineDelta` otherwise (a
/// wheel mouse). Windows sends only `LineDelta`, the wheel units over 120
/// times the system's lines per notch: a notch is a whole number of lines
/// on one axis, a precision touchpad's deltas are mostly fractions. Like
/// the page's `MOUSE_NOTCH_PX` (50 px, half a 100 px notch), a whole delta
/// counts as a notch only from [`NOTCH_MIN_LINES`] (half of Windows'
/// default 3 lines): a touchpad delta of 40 wheel units (1 line) pans,
/// one of 80 or more that lands on a whole line still zooms one step, and
/// with the system set to 1 line per notch a mouse wheel pans. A
/// high-resolution wheel's fractions pan, as in the page.
#[must_use]
pub fn classify_wheel_on(os: &str, delta: Wheel, ctrl: bool) -> WheelClass {
    let notch = match delta {
        Wheel::Pixels(..) => false,
        Wheel::Lines(..) if os == "macos" => true,
        Wheel::Lines(x, y) => {
            let whole = |v: f64| v.abs() >= NOTCH_MIN_LINES && v.fract() == 0.0;
            (x == 0.0 && whole(y)) || (y == 0.0 && whole(x))
        }
    };
    if notch {
        WheelClass::Zoom
    } else if ctrl {
        WheelClass::Pinch
    } else {
        WheelClass::Pan
    }
}

/// A wheel event as map input on the system `os`, with the modifiers held
/// and the pointer's position (physical pixels). Mirrors the page's
/// forwarding (`input::control`): a pan moves the content the way a
/// scrolled page moves, a Shift pan tilts on either axis, a pinch's upward
/// scroll zooms in. A pan or pinch needs the pointer's position.
#[must_use]
pub fn wheel_input(
    os: &str,
    delta: Wheel,
    mods: ModifiersState,
    pointer: Option<DVec2>,
) -> Option<MapInput> {
    let class = classify_wheel_on(os, delta, mods.control_key());
    // In the page's terms: physical pixels, `dy` positive scrolls down.
    let (dx, dy) = match delta {
        Wheel::Lines(x, y) => {
            if class == WheelClass::Zoom {
                return (y != 0.0 && y.is_finite()).then_some(MapInput::WheelLines(y));
            }
            // GTK's x comes negated (see [`Wheel`]).
            let x = if os == "linux" { -x } else { x };
            (x * PIXELS_PER_LINE, -y * PIXELS_PER_LINE)
        }
        Wheel::Pixels(x, y) => (x, -y),
    };
    if !(dx.is_finite() && dy.is_finite()) || (dx == 0.0 && dy == 0.0) {
        return None;
    }
    let at = pointer?;
    Some(match class {
        WheelClass::Pan if mods.shift_key() => {
            MapInput::TiltPixels(if dy == 0.0 { dx } else { dy })
        }
        WheelClass::Pan => MapInput::PanPixels {
            dx: -dx,
            dy: -dy,
            at,
        },
        WheelClass::Pinch if dy == 0.0 => return None,
        WheelClass::Pinch => MapInput::PinchPixels { dy, at },
        WheelClass::Zoom => return None,
    })
}

/// The mouse's back and forward side buttons as tao numbers them on this
/// system: X1 and X2 on Windows (1, 2), GDK's 8 and 9 on Linux, and
/// `buttonNumber` 3 and 4 on macOS.
#[must_use]
pub fn side_button(n: u16) -> Option<Button> {
    side_button_on(std::env::consts::OS, n)
}

/// [`side_button`] for the system named `os` (`std::env::consts::OS`).
#[must_use]
pub fn side_button_on(os: &str, n: u16) -> Option<Button> {
    let (back, forward) = match os {
        "windows" => (1, 2),
        "macos" => (3, 4),
        _ => (8, 9),
    };
    if n == back {
        Some(Button::Back)
    } else if n == forward {
        Some(Button::Forward)
    } else {
        None
    }
}

/// A native key press as the map takes it: the key with its modifiers
/// (Alt+Left and Alt+Right walk the history, Shift+Tab is not the map's),
/// and nothing for a repeat of a key that acts once per press (#132).
#[must_use]
pub fn key_input(code: KeyCode, repeat: bool, mods: ModifiersState) -> Option<MapInput> {
    // Ctrl+Enter or Cmd+Enter, as the page's `isOpenKey` has it: the map
    // has the key focus in docked layout, so the shell opens the selection
    // (#146, #128). Decoded for native keys only: in overlay layout the
    // page handles the chord before it forwards anything.
    let (ctrl, meta) = (mods.control_key(), mods.super_key());
    if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter)
        && (ctrl != meta)
        && !mods.alt_key()
        && !mods.shift_key()
    {
        return (!repeat).then_some(MapInput::Key(MapKey::OpenInEditor));
    }
    let key = key_with_modifiers(
        map_key(code)?,
        mods.shift_key(),
        mods.control_key(),
        mods.alt_key(),
        mods.super_key(),
    )?;
    (!(repeat && key.once())).then_some(MapInput::Key(key))
}

/// The map's keys (SDD 17.2), by physical position so they work on any
/// keyboard layout.
#[must_use]
pub fn map_key(code: KeyCode) -> Option<MapKey> {
    Some(match code {
        KeyCode::ArrowUp => MapKey::Arrow(Dir::Up),
        KeyCode::ArrowDown => MapKey::Arrow(Dir::Down),
        KeyCode::ArrowLeft => MapKey::Arrow(Dir::Left),
        KeyCode::ArrowRight => MapKey::Arrow(Dir::Right),
        KeyCode::KeyW => MapKey::Up,
        KeyCode::KeyS => MapKey::Down,
        KeyCode::KeyA => MapKey::Left,
        KeyCode::KeyD => MapKey::Right,
        KeyCode::Equal | KeyCode::NumpadAdd => MapKey::ZoomIn,
        KeyCode::Minus | KeyCode::NumpadSubtract => MapKey::ZoomOut,
        KeyCode::KeyQ => MapKey::RotateLeft,
        KeyCode::KeyE => MapKey::RotateRight,
        KeyCode::KeyR => MapKey::TiltUp,
        KeyCode::KeyF => MapKey::TiltDown,
        KeyCode::Home => MapKey::Fit,
        KeyCode::Enter | KeyCode::NumpadEnter => MapKey::Select,
        KeyCode::Backspace => MapKey::Up1,
        KeyCode::Escape => MapKey::Clear,
        KeyCode::Tab => MapKey::FocusNext,
        KeyCode::Digit2 => MapKey::Toggle2d,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_or_cmd_enter_opens_in_the_editor_once() {
        let open = Some(MapInput::Key(MapKey::OpenInEditor));
        for code in [KeyCode::Enter, KeyCode::NumpadEnter] {
            assert_eq!(key_input(code, false, ModifiersState::CONTROL), open);
            assert_eq!(key_input(code, false, ModifiersState::SUPER), open);
            assert_eq!(key_input(code, true, ModifiersState::CONTROL), None);
        }
        for mods in [
            ModifiersState::CONTROL | ModifiersState::SUPER,
            ModifiersState::CONTROL | ModifiersState::SHIFT,
            ModifiersState::SUPER | ModifiersState::ALT,
        ] {
            assert_ne!(key_input(KeyCode::Enter, false, mods), open, "{mods:?}");
        }
        assert_eq!(
            key_input(KeyCode::Enter, false, ModifiersState::empty()),
            Some(MapInput::Key(MapKey::Select))
        );
    }

    #[test]
    fn side_buttons_follow_each_system() {
        for (os, back, forward) in [("windows", 1, 2), ("macos", 3, 4), ("linux", 8, 9)] {
            assert_eq!(side_button_on(os, back), Some(Button::Back), "{os}");
            assert_eq!(side_button_on(os, forward), Some(Button::Forward), "{os}");
            assert_eq!(side_button_on(os, 7), None, "{os}");
        }
    }

    #[test]
    fn sdd_keys_map_to_camera_actions() {
        assert_eq!(map_key(KeyCode::KeyW), Some(MapKey::Up));
        assert_eq!(map_key(KeyCode::ArrowDown), Some(MapKey::Arrow(Dir::Down)));
        assert_eq!(map_key(KeyCode::KeyA), Some(MapKey::Left));
        assert_eq!(
            map_key(KeyCode::ArrowRight),
            Some(MapKey::Arrow(Dir::Right))
        );
        assert_eq!(map_key(KeyCode::Equal), Some(MapKey::ZoomIn));
        assert_eq!(map_key(KeyCode::NumpadSubtract), Some(MapKey::ZoomOut));
        assert_eq!(map_key(KeyCode::KeyQ), Some(MapKey::RotateLeft));
        assert_eq!(map_key(KeyCode::KeyE), Some(MapKey::RotateRight));
        assert_eq!(map_key(KeyCode::KeyR), Some(MapKey::TiltUp));
        assert_eq!(map_key(KeyCode::KeyF), Some(MapKey::TiltDown));
        assert_eq!(map_key(KeyCode::Home), Some(MapKey::Fit));
        assert_eq!(map_key(KeyCode::KeyZ), None);
        assert_eq!(map_key(KeyCode::Digit3), None);
        assert_eq!(map_key(KeyCode::Numpad2), None);
    }

    #[test]
    fn the_new_keys_and_their_modifiers() {
        let none = ModifiersState::empty();
        for (code, key) in [
            (KeyCode::Enter, MapKey::Select),
            (KeyCode::NumpadEnter, MapKey::Select),
            (KeyCode::Backspace, MapKey::Up1),
            (KeyCode::Escape, MapKey::Clear),
            (KeyCode::Tab, MapKey::FocusNext),
            (KeyCode::Digit2, MapKey::Toggle2d),
            (KeyCode::ArrowLeft, MapKey::Arrow(Dir::Left)),
            (KeyCode::KeyA, MapKey::Left),
        ] {
            assert_eq!(
                key_input(code, false, none),
                Some(MapInput::Key(key)),
                "{code:?}"
            );
        }
        // Alt alone with Left or Right walks the history.
        assert_eq!(
            key_input(KeyCode::ArrowLeft, false, ModifiersState::ALT),
            Some(MapInput::Key(MapKey::Back))
        );
        assert_eq!(
            key_input(KeyCode::ArrowRight, false, ModifiersState::ALT),
            Some(MapInput::Key(MapKey::Forward))
        );
        assert_eq!(
            key_input(
                KeyCode::ArrowLeft,
                false,
                ModifiersState::ALT | ModifiersState::CONTROL
            ),
            Some(MapInput::Key(MapKey::Arrow(Dir::Left)))
        );
        assert_eq!(key_input(KeyCode::Tab, false, ModifiersState::SHIFT), None);
        assert_eq!(
            key_input(KeyCode::Digit2, false, ModifiersState::SHIFT),
            None
        );
        // A held Enter, Esc, Tab, Backspace or 2 acts once; arrows repeat.
        for code in [
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Tab,
            KeyCode::Backspace,
            KeyCode::Digit2,
        ] {
            assert_eq!(key_input(code, true, none), None, "{code:?}");
        }
        assert_eq!(
            key_input(KeyCode::ArrowLeft, true, ModifiersState::ALT),
            None
        );
        assert!(key_input(KeyCode::ArrowUp, true, none).is_some());
    }

    const AT: DVec2 = DVec2::new(300.0, 200.0);

    #[test]
    fn wheel_classes_follow_what_each_system_sends() {
        use WheelClass::{Pan, Pinch, Zoom};
        let cases = [
            // macOS: precise deltas (trackpad, Magic Mouse) pan, Ctrl
            // makes them a pinch; a wheel mouse's lines zoom, Ctrl or not.
            ("macos", Wheel::Pixels(0.0, -6.5), false, Pan),
            ("macos", Wheel::Pixels(3.0, 0.0), false, Pan),
            ("macos", Wheel::Pixels(0.0, 120.0), false, Pan),
            ("macos", Wheel::Pixels(0.0, -2.0), true, Pinch),
            ("macos", Wheel::Lines(0.0, 1.0), false, Zoom),
            ("macos", Wheel::Lines(0.0, 0.3), false, Zoom),
            ("macos", Wheel::Lines(0.0, -1.0), true, Zoom),
            // Windows: a notch is whole lines on one axis (3 by default);
            // a precision touchpad's fractions pan, with Ctrl they pinch.
            ("windows", Wheel::Lines(0.0, 3.0), false, Zoom),
            ("windows", Wheel::Lines(0.0, -6.0), true, Zoom),
            ("windows", Wheel::Lines(3.0, 0.0), false, Zoom),
            ("windows", Wheel::Lines(0.0, 0.25), false, Pan),
            // A touchpad's 40 units are one whole line: still a pan.
            ("windows", Wheel::Lines(0.0, 1.0), false, Pan),
            ("windows", Wheel::Lines(0.0, -1.0), true, Pinch),
            ("windows", Wheel::Lines(0.0, 2.0), false, Zoom),
            ("windows", Wheel::Lines(-0.475, 0.0), false, Pan),
            ("windows", Wheel::Lines(0.0, -0.1), true, Pinch),
            ("linux", Wheel::Lines(0.5, 0.25), false, Pan),
            ("linux", Wheel::Lines(0.0, -3.0), false, Zoom),
        ];
        for (os, delta, ctrl, class) in cases {
            assert_eq!(
                classify_wheel_on(os, delta, ctrl),
                class,
                "{os} {delta:?} ctrl={ctrl}"
            );
        }
    }

    #[test]
    fn two_finger_scroll_pans_and_a_mouse_wheel_zooms_on_macos() {
        let none = ModifiersState::empty();
        // Fingers move down (content down, tao y positive): the ground
        // under the pointer moves down with them.
        assert_eq!(
            wheel_input("macos", Wheel::Pixels(4.0, 10.0), none, Some(AT)),
            Some(MapInput::PanPixels {
                dx: -4.0,
                dy: 10.0,
                at: AT
            })
        );
        assert_eq!(
            wheel_input("macos", Wheel::Lines(0.0, 1.0), none, Some(AT)),
            Some(MapInput::WheelLines(1.0))
        );
        // A notch zooms even before the pointer has moved.
        assert_eq!(
            wheel_input("macos", Wheel::Lines(0.0, -2.0), none, None),
            Some(MapInput::WheelLines(-2.0))
        );
        // Shift + scroll tilts, on either axis; page convention, down
        // positive.
        assert_eq!(
            wheel_input(
                "macos",
                Wheel::Pixels(0.0, 8.0),
                ModifiersState::SHIFT,
                Some(AT)
            ),
            Some(MapInput::TiltPixels(-8.0))
        );
        assert_eq!(
            wheel_input(
                "macos",
                Wheel::Pixels(5.0, 0.0),
                ModifiersState::SHIFT,
                Some(AT)
            ),
            Some(MapInput::TiltPixels(5.0))
        );
        // Ctrl + scroll is a pinch: scrolling up (tao y positive) zooms in.
        assert_eq!(
            wheel_input(
                "macos",
                Wheel::Pixels(0.0, 4.0),
                ModifiersState::CONTROL,
                Some(AT)
            ),
            Some(MapInput::PinchPixels { dy: -4.0, at: AT })
        );
    }

    #[test]
    fn windows_touchpad_lines_pan_and_pinch_in_pixels() {
        let none = ModifiersState::empty();
        assert_eq!(
            wheel_input("windows", Wheel::Lines(0.0, 0.25), none, Some(AT)),
            Some(MapInput::PanPixels {
                dx: -0.0,
                dy: 0.25 * PIXELS_PER_LINE,
                at: AT
            })
        );
        assert_eq!(
            wheel_input(
                "windows",
                Wheel::Lines(0.0, 3.0),
                ModifiersState::CONTROL,
                Some(AT)
            ),
            Some(MapInput::WheelLines(3.0))
        );
        assert_eq!(
            wheel_input(
                "windows",
                Wheel::Lines(0.0, -0.5),
                ModifiersState::CONTROL,
                Some(AT)
            ),
            Some(MapInput::PinchPixels {
                dy: 0.5 * PIXELS_PER_LINE,
                at: AT
            })
        );
    }

    #[test]
    fn linux_horizontal_scroll_pans_the_same_way_as_elsewhere() {
        let none = ModifiersState::empty();
        // Scroll right: tao gives +x on Windows and -x on Linux (GTK).
        let right = Some(MapInput::PanPixels {
            dx: -0.5 * PIXELS_PER_LINE,
            dy: 0.0,
            at: AT,
        });
        assert_eq!(
            wheel_input("windows", Wheel::Lines(0.5, 0.0), none, Some(AT)),
            right
        );
        assert_eq!(
            wheel_input("linux", Wheel::Lines(-0.5, 0.0), none, Some(AT)),
            right
        );
        assert_eq!(
            wheel_input(
                "linux",
                Wheel::Lines(-0.5, 0.0),
                ModifiersState::SHIFT,
                Some(AT)
            ),
            Some(MapInput::TiltPixels(0.5 * PIXELS_PER_LINE))
        );
    }

    #[test]
    fn wheel_input_drops_what_it_cannot_place() {
        let none = ModifiersState::empty();
        // A pan or pinch needs the pointer's position.
        assert_eq!(
            wheel_input("macos", Wheel::Pixels(0.0, 3.0), none, None),
            None
        );
        for delta in [
            Wheel::Pixels(0.0, 0.0),
            Wheel::Pixels(f64::NAN, 1.0),
            Wheel::Lines(0.0, 0.0),
            Wheel::Lines(0.0, f64::INFINITY),
        ] {
            assert_eq!(
                wheel_input("macos", delta, none, Some(AT)),
                None,
                "{delta:?}"
            );
            assert_eq!(
                wheel_input("windows", delta, none, Some(AT)),
                None,
                "{delta:?}"
            );
        }
        // A sideways pinch has nothing to zoom by.
        assert_eq!(
            wheel_input(
                "macos",
                Wheel::Pixels(3.0, 0.0),
                ModifiersState::CONTROL,
                Some(AT)
            ),
            None
        );
    }

    #[test]
    fn modifiers_are_tracked_for_the_history_keys() {
        let mut mods = ModifiersState::empty();
        let changed = WindowEvent::ModifiersChanged(ModifiersState::ALT);
        assert_eq!(
            map_input(&changed, &mut mods, &mut None),
            Some(MapInput::Modifiers {
                shift: false,
                shortcut: true
            })
        );
        assert_eq!(mods, ModifiersState::ALT);
        assert_eq!(
            map_input(&WindowEvent::Focused(false), &mut mods, &mut None),
            Some(MapInput::FocusLost)
        );
        assert_eq!(mods, ModifiersState::empty());
    }
}
