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
use tauri_runtime_wry::tao::keyboard::KeyCode;
use tauri_runtime_wry::{
    Context, EventLoopIterationContext, Message, Plugin, PluginBuilder, WebContextStore,
};

use crate::native_input::{Button, MapInput, MapKey};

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
}

impl PluginBuilder<EventLoopMessage> for InputPluginBuilder {
    type Plugin = InputPlugin;

    fn build(self, _context: Context<EventLoopMessage>) -> Self::Plugin {
        InputPlugin { tx: self.tx }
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
            && let Some(input) = map_input(event)
        {
            // The receiver goes away when the window closes; nothing to do.
            let _ = self.tx.send(input);
        }
        // Never stop Tauri from handling the event.
        false
    }
}

fn map_input(event: &WindowEvent<'_>) -> Option<MapInput> {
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
        WindowEvent::ModifiersChanged(m) => Some(MapInput::Modifiers {
            shift: m.shift_key(),
            shortcut: m.control_key() || m.alt_key() || m.super_key(),
        }),
        WindowEvent::Focused(false) => Some(MapInput::FocusLost),
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            map_key(event.physical_key).map(MapInput::Key)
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

/// The map's keys (SDD 17.2), by physical position so they work on any
/// keyboard layout.
#[must_use]
pub fn map_key(code: KeyCode) -> Option<MapKey> {
    Some(match code {
        KeyCode::ArrowUp | KeyCode::KeyW => MapKey::Up,
        KeyCode::ArrowDown | KeyCode::KeyS => MapKey::Down,
        KeyCode::ArrowLeft | KeyCode::KeyA => MapKey::Left,
        KeyCode::ArrowRight | KeyCode::KeyD => MapKey::Right,
        KeyCode::Equal | KeyCode::NumpadAdd => MapKey::ZoomIn,
        KeyCode::Minus | KeyCode::NumpadSubtract => MapKey::ZoomOut,
        KeyCode::KeyQ => MapKey::RotateLeft,
        KeyCode::KeyE => MapKey::RotateRight,
        KeyCode::KeyR => MapKey::TiltUp,
        KeyCode::KeyF => MapKey::TiltDown,
        KeyCode::Home => MapKey::Fit,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(map_key(KeyCode::ArrowDown), Some(MapKey::Down));
        assert_eq!(map_key(KeyCode::KeyA), Some(MapKey::Left));
        assert_eq!(map_key(KeyCode::ArrowRight), Some(MapKey::Right));
        assert_eq!(map_key(KeyCode::Equal), Some(MapKey::ZoomIn));
        assert_eq!(map_key(KeyCode::NumpadSubtract), Some(MapKey::ZoomOut));
        assert_eq!(map_key(KeyCode::KeyQ), Some(MapKey::RotateLeft));
        assert_eq!(map_key(KeyCode::KeyE), Some(MapKey::RotateRight));
        assert_eq!(map_key(KeyCode::KeyR), Some(MapKey::TiltUp));
        assert_eq!(map_key(KeyCode::KeyF), Some(MapKey::TiltDown));
        assert_eq!(map_key(KeyCode::Home), Some(MapKey::Fit));
        assert_eq!(map_key(KeyCode::KeyZ), None);
        assert_eq!(map_key(KeyCode::Enter), None);
    }
}
