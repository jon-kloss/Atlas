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

use std::sync::mpsc::Sender;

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
use crate::native_input::{Button, Dir, MapInput, MapKey};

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
    /// The modifiers held, for Alt+Left and Alt+Right (#132).
    mods: ModifiersState,
}

impl PluginBuilder<EventLoopMessage> for InputPluginBuilder {
    type Plugin = InputPlugin;

    fn build(self, _context: Context<EventLoopMessage>) -> Self::Plugin {
        InputPlugin {
            tx: self.tx,
            mods: ModifiersState::empty(),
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
            && let Some(input) = map_input(event, &mut self.mods)
        {
            // The receiver goes away when the window closes; nothing to do.
            let _ = self.tx.send(input);
        }
        // Never stop Tauri from handling the event.
        false
    }
}

fn map_input(event: &WindowEvent<'_>, mods: &mut ModifiersState) -> Option<MapInput> {
    match event {
        WindowEvent::CursorMoved { position, .. } => Some(MapInput::PointerMoved {
            x: position.x,
            y: position.y,
        }),
        WindowEvent::CursorLeft { .. } => Some(MapInput::PointerLeft),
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
        WindowEvent::MouseWheel { delta, .. } => match delta {
            MouseScrollDelta::LineDelta(_, y) => Some(MapInput::WheelLines(f64::from(*y))),
            MouseScrollDelta::PixelDelta(p) => Some(MapInput::WheelPixels(p.y)),
            _ => None,
        },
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

    #[test]
    fn modifiers_are_tracked_for_the_history_keys() {
        let mut mods = ModifiersState::empty();
        let changed = WindowEvent::ModifiersChanged(ModifiersState::ALT);
        assert_eq!(
            map_input(&changed, &mut mods),
            Some(MapInput::Modifiers {
                shift: false,
                shortcut: true
            })
        );
        assert_eq!(mods, ModifiersState::ALT);
        assert_eq!(
            map_input(&WindowEvent::Focused(false), &mut mods),
            Some(MapInput::FocusLost)
        );
        assert_eq!(mods, ModifiersState::empty());
    }
}
