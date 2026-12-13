//! Native input for the map rectangle in docked layout (decision 0009).
//!
//! In docked layout no webview covers the map, so pointer, wheel and key
//! events over it arrive as native window events (read from tao in
//! `shell.rs`). They are turned into [`MapInput`] and applied to the camera
//! here, following the controls in SDD 17.2.
//!
//! Overlay layout (#12) uses the same [`MapController`]: input forwarded by
//! the page is turned into [`MapInput`] (`input::control::map_inputs`), so
//! both layouts share one controller.

use atlas_render::MapCamera;
use glam::DVec2;

use crate::layout::PxRect;
use crate::nav::auto_tilt::{TiltCurve, tilt_about};

/// Mouse buttons the map uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    /// The mouse's back side button (SDD 17.2: back through history).
    Back,
    /// The mouse's forward side button.
    Forward,
}

/// A screen direction: up is away from the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// Keys the map uses (SDD 17.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapKey {
    /// W A S D: always pan.
    Up,
    Down,
    Left,
    Right,
    /// An arrow key: pans, or moves the keyboard focus to the next building
    /// that way once a building has it (#132).
    Arrow(Dir),
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    TiltUp,
    TiltDown,
    Fit,
    /// Enter: select the focused building, or zoom into it when it is
    /// already the selection.
    Select,
    /// Backspace: up one level.
    Up1,
    /// Esc: clear the focus, else the selection.
    Clear,
    /// Tab: put the keyboard focus on a building.
    FocusNext,
    /// `2`: switch between 3D and 2D.
    Toggle2d,
    /// Alt+Left: back through the view history. Acts even though Alt is a
    /// shortcut modifier (the decoders produce it only for Alt+Left).
    Back,
    /// Alt+Right: forward through the view history.
    Forward,
    /// Ctrl+Enter or Cmd+Enter: open the selection in the editor (#146).
    /// Acts although Ctrl or Cmd is held; decoded from native keys only.
    OpenInEditor,
}

impl MapKey {
    /// Keys that act once per press: an operating-system repeat of one is
    /// dropped by the decoders (#132). Movement keys repeat.
    #[must_use]
    pub const fn once(self) -> bool {
        matches!(
            self,
            Self::Select
                | Self::Up1
                | Self::Clear
                | Self::FocusNext
                | Self::Toggle2d
                | Self::Back
                | Self::Forward
                | Self::OpenInEditor
        )
    }
}

/// What a key asks of the session (#132), beyond moving the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Put the keyboard focus on a building (Tab).
    FocusNext,
    /// Move the focus to the next building that way (an arrow while a
    /// building has the focus).
    Move(Dir),
    /// Select the focused building, or zoom into it (Enter).
    Select,
    /// Up one level (Backspace).
    Up1,
    /// Clear the focus, else the selection (Esc).
    Clear,
    /// Switch between 3D and 2D (`2`).
    Toggle2d,
    /// Open the selection in the editor (Ctrl+Enter or Cmd+Enter, #146).
    OpenInEditor,
}

/// One input event, in physical pixels relative to the window's client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MapInput {
    PointerMoved {
        x: f64,
        y: f64,
    },
    PointerLeft,
    /// A button's release went missing (the page saw a move with it no
    /// longer held): ends its drag, and is never a click.
    ButtonLost(Button),
    Button {
        button: Button,
        pressed: bool,
    },
    /// Wheel in lines; positive scrolls up (zooms in).
    WheelLines(f64),
    /// Wheel or trackpad scroll in pixels; positive scrolls up.
    WheelPixels(f64),
    /// A key press, or an operating-system repeat of one.
    Key(MapKey),
    /// Modifier keys changed. `shortcut` is Ctrl, Alt or the Command/Windows
    /// key: while one is held, keys belong to system and app shortcuts and
    /// never move the map.
    Modifiers {
        shift: bool,
        shortcut: bool,
    },
    /// Keyboard focus left the window: forget held buttons and modifiers.
    FocusLost,
    /// Trackpad scroll or one-finger touch drag (#133): the ground that was
    /// at `at - (dx, dy)` comes to `at` (physical pixels).
    PanPixels {
        dx: f64,
        dy: f64,
        at: DVec2,
    },
    /// Pinch (or Ctrl + scroll): `scale` above 1 spreads the fingers and
    /// zooms in, about `at` (physical pixels).
    Pinch {
        scale: f64,
        at: DVec2,
    },
    /// A trackpad pinch or Ctrl + scroll as a wheel delta in physical
    /// pixels: negative (up) zooms in, about `at`.
    PinchPixels {
        dy: f64,
        at: DVec2,
    },
    /// Two-finger twist: radians clockwise on screen, about `at`. The map
    /// turns with the fingers.
    Twist {
        radians: f64,
        at: DVec2,
    },
    /// Two-finger vertical drag, or Shift + trackpad scroll: physical
    /// pixels, down positive, as Shift + right-drag. A tilt by hand.
    TiltPixels(f64),
    /// A tap with `fingers` fingers at `at` (physical pixels); `double` for
    /// the second of a one-finger double tap.
    Tap {
        fingers: u8,
        at: DVec2,
        double: bool,
    },
}

/// Zoom factor per wheel line (below 1 moves closer).
pub const ZOOM_PER_LINE: f64 = 0.85;
/// Pixels of trackpad scroll that count as one wheel line.
pub const PIXELS_PER_LINE: f64 = 40.0;
/// Logical pixels of pinch wheel delta (Ctrl wheel) per factor of e in
/// zoom: a pinch's many small deltas zoom smoothly (#133).
pub const PINCH_PIXELS_PER_E: f64 = 100.0;
/// Most radians the tilt moves toward the follow-zoom curve in one zoom
/// step (#133): about 5 degrees.
pub const FOLLOW_STEP: f64 = 0.09;
/// Radians of heading per pixel of right-drag.
pub const ROTATE_PER_PIXEL: f64 = 0.005;
/// Radians of tilt per pixel of shift + right-drag.
pub const TILT_PER_PIXEL: f64 = 0.004;
/// Fraction of the visible height a movement key pans.
pub const KEY_PAN_FRACTION: f64 = 0.1;
/// Heading change per rotate key press.
pub const KEY_ROTATE: f64 = std::f64::consts::PI / 24.0;
/// Tilt change per tilt key press.
pub const KEY_TILT: f64 = 0.05;
/// Zoom factor per zoom key press.
pub const KEY_ZOOM: f64 = 0.8;
/// A left press and release closer than this (logical pixels, the farthest
/// the pointer got from the press) is a click; farther, it was a drag.
pub const CLICK_SLOP: f64 = 4.0;
/// Two clicks at most this far apart in time (ms) make a double-click.
/// Fixed: the forwarded path cannot read the system setting (#131).
pub const DOUBLE_CLICK_MS: f64 = 500.0;
/// ... and at most this far apart on screen (logical pixels).
pub const DOUBLE_CLICK_SLOP: f64 = 5.0;

/// What a pointer drag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Pan,
    Rotate,
    Tilt,
}

/// The pointer and button state between events, and the camera gestures it
/// produces.
#[derive(Clone, Debug)]
pub struct MapController {
    pointer: Option<DVec2>,
    drag: Option<Drag>,
    shift: bool,
    shortcut: bool,
    /// Physical pixels per logical pixel, for the click thresholds.
    scale: f64,
    /// The left press that may become a click: where it was, and the
    /// farthest the pointer has got from it since (physical pixels).
    press: Option<(DVec2, f64)>,
    /// The last single click, `(where, when)`, that a second may pair with.
    last_click: Option<(DVec2, f64)>,
    /// A building has the keyboard focus: arrows move it instead of
    /// panning (#132). Set by Tab and cleared by Esc at once, and set from
    /// the session's focus once a frame ([`MapController::set_map_focus`]).
    map_focus: bool,
    /// Tilt follows zoom along this curve (#133), while `user_tilt` is
    /// not set. Set by the shell from the city and the view.
    tilt_curve: Option<TiltCurve>,
    /// The user set the tilt by hand: tilt no longer follows zoom for the
    /// rest of the run (SDD 17.2).
    user_tilt: bool,
}

impl Default for MapController {
    fn default() -> Self {
        MapController {
            pointer: None,
            drag: None,
            shift: false,
            shortcut: false,
            scale: 1.0,
            press: None,
            last_click: None,
            map_focus: false,
            tilt_curve: None,
            user_tilt: false,
        }
    }
}

/// A click on the map (#131): a left press and release that moved less than
/// [`CLICK_SLOP`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    /// Where, in the controller's physical pixels.
    pub at: DVec2,
    /// The second click of a double-click.
    pub double: bool,
}

/// A side button: a step through the view history (#129).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Back,
    Forward,
}

/// What applying one input did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Applied {
    /// The camera changed.
    pub moved: bool,
    /// The user asked to frame everything (middle click or Home).
    pub fit: bool,
    /// The map should take keyboard focus (a press inside it).
    pub focus: bool,
    /// A click or double-click to pick at.
    pub click: Option<Click>,
    /// A side button pressed over the map, or Alt+Left or Alt+Right.
    pub nav: Option<NavKey>,
    /// A key for the session: focus, select, up, clear, 2D (#132).
    pub key: Option<KeyAction>,
}

impl MapController {
    /// Sets the window's scale factor (physical pixels per logical pixel);
    /// the click thresholds are in logical pixels.
    pub fn set_scale(&mut self, scale: f64) {
        if scale.is_finite() && scale > 0.0 {
            self.scale = scale;
        }
    }

    /// Where a hover pick should look: the pointer, while it is over `map`
    /// and no button is held. `None` when it left or a gesture runs.
    #[must_use]
    pub fn hover_point(&self, map: PxRect) -> Option<DVec2> {
        if self.drag.is_some() || self.press.is_some() {
            return None;
        }
        self.pointer.filter(|p| map.contains(p.x, p.y))
    }

    /// Whether a building has the keyboard focus, as the session has it.
    pub fn set_map_focus(&mut self, on: bool) {
        self.map_focus = on;
    }

    /// Whether arrows move the keyboard focus rather than pan.
    #[must_use]
    pub fn map_focus(&self) -> bool {
        self.map_focus
    }

    /// The curve tilt follows zoom along (#133), `None` with no city.
    pub fn set_tilt_curve(&mut self, curve: Option<TiltCurve>) {
        self.tilt_curve = curve;
    }

    /// The curve in force: `None` once the user tilted by hand.
    #[must_use]
    pub fn auto_tilt(&self) -> Option<TiltCurve> {
        self.tilt_curve.filter(|_| !self.user_tilt)
    }

    /// Whether the user has set the tilt by hand in this run.
    #[must_use]
    pub fn user_tilt(&self) -> bool {
        self.user_tilt
    }

    /// After a zoom about `at`: the tilt follows the new distance, keeping
    /// the ground under `at` in place. Not in 2D, where tilt is not drawn.
    fn follow_zoom(&self, camera: &mut MapCamera, at: DVec2) {
        if let Some(curve) = self.auto_tilt()
            && camera.projection == atlas_render::Projection::Perspective
        {
            // Eased: one zoom step moves the tilt at most this far toward
            // the curve, so a view at another tilt (Code's facade, a
            // history step) does not lurch on the first wheel notch.
            let want = curve.tilt_for(camera.distance);
            let step = (want - camera.tilt).clamp(-FOLLOW_STEP, FOLLOW_STEP);
            tilt_about(camera, at, camera.tilt + step);
        }
    }

    /// Whether a button gesture (drag or press) is in progress.
    #[must_use]
    pub fn held(&self) -> bool {
        self.drag.is_some() || self.press.is_some()
    }

    /// Applies one input to `camera`. Presses only start gestures inside
    /// `map`; a drag that began inside keeps going when the pointer leaves.
    /// Keys always act: they only reach the native window when the map has
    /// focus. `now_ms` is when the input happened, for double-clicks.
    pub fn apply(
        &mut self,
        input: MapInput,
        camera: &mut MapCamera,
        map: PxRect,
        now_ms: f64,
    ) -> Applied {
        let mut out = Applied::default();
        match input {
            MapInput::PointerMoved { x, y } => {
                let to = DVec2::new(x, y);
                if let Some((at, far)) = self.press.as_mut() {
                    *far = far.max(to.distance(*at));
                }
                if let (Some(from), Some(drag)) = (self.pointer, self.drag) {
                    let d = to - from;
                    match drag {
                        Drag::Pan => camera.pan_screen(from, to),
                        Drag::Rotate => camera.rotate(d.x * ROTATE_PER_PIXEL),
                        Drag::Tilt => {
                            self.user_tilt |= d.y != 0.0;
                            camera.set_tilt(camera.tilt + d.y * TILT_PER_PIXEL);
                        }
                    }
                    out.moved = d != DVec2::ZERO;
                }
                self.pointer = Some(to);
            }
            MapInput::PointerLeft => {
                // Keep the drag: the press is still held and the window
                // reports the release even outside (pointer capture).
                if self.drag.is_none() {
                    self.pointer = None;
                }
            }
            MapInput::Button { button, pressed } => {
                let inside = self.pointer.is_some_and(|p| map.contains(p.x, p.y));
                if pressed && inside {
                    out.focus = true;
                    match button {
                        Button::Left => {
                            // Pans at once; only a release within the
                            // slop counts as a click.
                            self.drag = Some(Drag::Pan);
                            self.press = self.pointer.map(|p| (p, 0.0));
                        }
                        Button::Right => {
                            self.drag = Some(if self.shift { Drag::Tilt } else { Drag::Rotate });
                        }
                        Button::Middle => out.fit = true,
                        Button::Back => out.nav = Some(NavKey::Back),
                        Button::Forward => out.nav = Some(NavKey::Forward),
                    }
                } else if !pressed {
                    if button == Button::Left
                        && let Some((at, far)) = self.press.take()
                    {
                        out.click = self.click(at, far, now_ms);
                    }
                    let ends = matches!(
                        (button, self.drag),
                        (Button::Left, Some(Drag::Pan))
                            | (Button::Right, Some(Drag::Rotate | Drag::Tilt))
                    );
                    if ends {
                        self.drag = None;
                    }
                }
            }
            MapInput::ButtonLost(button) => {
                if button == Button::Left {
                    self.press = None;
                    self.last_click = None;
                }
                let ends = matches!(
                    (button, self.drag),
                    (Button::Left, Some(Drag::Pan))
                        | (Button::Right, Some(Drag::Rotate | Drag::Tilt))
                );
                if ends {
                    self.drag = None;
                }
            }
            MapInput::WheelLines(lines) => out.moved = self.zoom(camera, map, lines),
            MapInput::WheelPixels(px) => out.moved = self.zoom(camera, map, px / PIXELS_PER_LINE),
            // History keys come decoded from Alt+arrow: Alt is held.
            MapInput::Key(MapKey::Back) => out.nav = Some(NavKey::Back),
            MapInput::Key(MapKey::Forward) => out.nav = Some(NavKey::Forward),
            MapInput::Key(MapKey::OpenInEditor) => out.key = Some(KeyAction::OpenInEditor),
            MapInput::Key(_) if self.shortcut => {}
            MapInput::Key(key) => {
                let (cx, cy) = map.centre();
                let centre = DVec2::new(cx, cy);
                match key {
                    MapKey::Up => key_pan(camera, Dir::Up),
                    MapKey::Down => key_pan(camera, Dir::Down),
                    MapKey::Left => key_pan(camera, Dir::Left),
                    MapKey::Right => key_pan(camera, Dir::Right),
                    MapKey::Arrow(d) if self.map_focus => out.key = Some(KeyAction::Move(d)),
                    MapKey::Arrow(d) => key_pan(camera, d),
                    MapKey::ZoomIn => {
                        camera.zoom_about(centre, KEY_ZOOM);
                        self.follow_zoom(camera, centre);
                    }
                    MapKey::ZoomOut => {
                        camera.zoom_about(centre, 1.0 / KEY_ZOOM);
                        self.follow_zoom(camera, centre);
                    }
                    MapKey::RotateLeft => camera.rotate(-KEY_ROTATE),
                    MapKey::RotateRight => camera.rotate(KEY_ROTATE),
                    MapKey::TiltUp => {
                        self.user_tilt = true;
                        camera.set_tilt(camera.tilt + KEY_TILT);
                    }
                    MapKey::TiltDown => {
                        self.user_tilt = true;
                        camera.set_tilt(camera.tilt - KEY_TILT);
                    }
                    MapKey::Fit => out.fit = true,
                    MapKey::FocusNext => {
                        // Arrows right after Tab, in the same batch, move
                        // the focus; with nothing focused they pan there.
                        self.map_focus = true;
                        out.key = Some(KeyAction::FocusNext);
                    }
                    MapKey::Clear => {
                        self.map_focus = false;
                        out.key = Some(KeyAction::Clear);
                    }
                    MapKey::Select => out.key = Some(KeyAction::Select),
                    MapKey::Up1 => out.key = Some(KeyAction::Up1),
                    MapKey::Toggle2d => out.key = Some(KeyAction::Toggle2d),
                    MapKey::Back | MapKey::Forward | MapKey::OpenInEditor => {}
                }
                out.moved = out.key.is_none() && key != MapKey::Fit;
            }
            MapInput::Modifiers { shift, shortcut } => {
                self.shift = shift;
                self.shortcut = shortcut;
            }
            MapInput::FocusLost => {
                self.drag = None;
                self.press = None;
                self.shift = false;
                self.shortcut = false;
            }
            MapInput::PanPixels { dx, dy, at } => {
                let d = DVec2::new(dx, dy);
                // No map check: a gesture keeps going over a panel while
                // the surface holds the pointer, as a drag does.
                if d.is_finite() && d != DVec2::ZERO && at.is_finite() {
                    camera.pan_screen(at - d, at);
                    out.moved = true;
                }
            }
            MapInput::PinchPixels { dy, at } => {
                let scale = (-dy / (PINCH_PIXELS_PER_E * self.scale)).exp();
                return self.apply(MapInput::Pinch { scale, at }, camera, map, now_ms);
            }
            MapInput::Pinch { scale, at } => {
                if scale.is_finite() && scale > 0.0 && scale != 1.0 && at.is_finite() {
                    camera.zoom_about(at, 1.0 / scale);
                    self.follow_zoom(camera, at);
                    out.moved = true;
                }
            }
            MapInput::Twist { radians, at } => {
                if radians.is_finite() && radians != 0.0 && at.is_finite() {
                    // The ground under the fingers stays under them.
                    let before = camera.ground_point(at);
                    camera.rotate(-radians);
                    if let (Some(b), Some(a)) = (before, camera.ground_point(at)) {
                        camera.target += b - a;
                    }
                    out.moved = true;
                }
            }
            MapInput::TiltPixels(dy) => {
                if dy.is_finite() && dy != 0.0 {
                    self.user_tilt = true;
                    camera.set_tilt(camera.tilt + dy * TILT_PER_PIXEL);
                    out.moved = true;
                }
            }
            MapInput::Tap {
                fingers,
                at,
                double,
            } => {
                if !inside(map, at) {
                    return out;
                }
                out.focus = true;
                // SDD 17.2: a tap selects (or clears on empty ground) and a
                // double tap zooms into, as a click and a double-click do;
                // two fingers go up one level, three fit everything.
                match fingers {
                    1 => out.click = Some(Click { at, double }),
                    2 => out.key = Some(KeyAction::Up1),
                    3 => out.fit = true,
                    _ => {}
                }
            }
        }
        out
    }

    /// A left release: a click when the pointer stayed within
    /// [`CLICK_SLOP`] of the press, the second of a double-click when the
    /// last click was close enough in time and place.
    fn click(&mut self, at: DVec2, far: f64, now_ms: f64) -> Option<Click> {
        if far >= CLICK_SLOP * self.scale {
            self.last_click = None;
            return None;
        }
        let double = self.last_click.is_some_and(|(p, t)| {
            let dt = now_ms - t;
            (0.0..=DOUBLE_CLICK_MS).contains(&dt)
                && p.distance(at) <= DOUBLE_CLICK_SLOP * self.scale
        });
        // A double-click ends the pair: a third click starts a new one.
        self.last_click = if double { None } else { Some((at, now_ms)) };
        Some(Click { at, double })
    }

    fn zoom(&self, camera: &mut MapCamera, map: PxRect, lines: f64) -> bool {
        if !lines.is_finite() || lines == 0.0 {
            return false;
        }
        let Some(p) = self.pointer.filter(|p| map.contains(p.x, p.y)) else {
            return false;
        };
        camera.zoom_about(p, ZOOM_PER_LINE.powf(lines));
        self.follow_zoom(camera, p);
        true
    }
}

fn inside(map: PxRect, at: DVec2) -> bool {
    at.is_finite() && map.contains(at.x, at.y)
}

/// One movement-key step of panning in the screen direction `dir`.
pub fn key_pan(camera: &mut MapCamera, dir: Dir) {
    let step = visible_height(camera) * KEY_PAN_FRACTION;
    match dir {
        Dir::Up => camera.pan_view(0.0, step),
        Dir::Down => camera.pan_view(0.0, -step),
        Dir::Left => camera.pan_view(-step, 0.0),
        Dir::Right => camera.pan_view(step, 0.0),
    }
}

/// Ground cells visible from top to bottom at the target.
fn visible_height(camera: &MapCamera) -> f64 {
    2.0 * camera.distance * (camera.fov_y * 0.5).tan()
}

/// Frames `min..max` in the map rectangle of a surface of `surface` pixels.
/// The renderer draws the whole surface and the docked panels cover its
/// sides, so the camera is fitted to the rectangle's size and then shifted
/// so the target sits at the rectangle's centre.
pub fn frame_in_rect(
    camera: &mut MapCamera,
    min: DVec2,
    max: DVec2,
    surface: (u32, u32),
    map: PxRect,
) {
    if map.is_empty() {
        camera.set_viewport(surface.0, surface.1);
        camera.fit(min, max);
        return;
    }
    camera.set_viewport(map.width, map.height);
    camera.fit(min, max);
    camera.set_viewport(surface.0, surface.1);
    let window_centre = DVec2::new(f64::from(surface.0), f64::from(surface.1)) * 0.5;
    let (cx, cy) = map.centre();
    camera.pan_screen(window_centre, DVec2::new(cx, cy));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: PxRect = PxRect {
        x: 100,
        y: 0,
        width: 800,
        height: 600,
    };

    fn camera() -> MapCamera {
        let mut c = MapCamera::default();
        c.set_viewport(1300, 600);
        c.target = DVec2::new(50.0, 50.0);
        c
    }

    fn feed(ctl: &mut MapController, cam: &mut MapCamera, inputs: &[MapInput]) -> Applied {
        let mut last = Applied::default();
        for i in inputs {
            last = ctl.apply(*i, cam, MAP, 0.0);
        }
        last
    }

    #[test]
    fn left_drag_pans_and_stops_on_release() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let start = cam.target;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: 500.0, y: 300.0 },
                MapInput::Button {
                    button: Button::Left,
                    pressed: true,
                },
            ],
        );
        assert!(a.focus);
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::PointerMoved { x: 560.0, y: 300.0 }],
        );
        let moved = cam.target;
        assert_ne!(moved, start);
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::Button {
                    button: Button::Left,
                    pressed: false,
                },
                MapInput::PointerMoved { x: 600.0, y: 300.0 },
            ],
        );
        assert_eq!(cam.target, moved, "no pan after release");
    }

    #[test]
    fn presses_outside_the_map_are_ignored() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: 50.0, y: 300.0 },
                MapInput::Button {
                    button: Button::Left,
                    pressed: true,
                },
                MapInput::PointerMoved { x: 950.0, y: 300.0 },
                MapInput::WheelLines(3.0),
                MapInput::Button {
                    button: Button::Middle,
                    pressed: true,
                },
            ],
        );
        assert_eq!(cam, before);
        assert!(!a.fit && !a.focus);
    }

    #[test]
    fn right_drag_rotates_and_shift_right_drag_tilts() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let (h0, t0) = (cam.heading, cam.tilt);
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: 500.0, y: 300.0 },
                MapInput::Button {
                    button: Button::Right,
                    pressed: true,
                },
                MapInput::PointerMoved { x: 600.0, y: 300.0 },
                MapInput::Button {
                    button: Button::Right,
                    pressed: false,
                },
            ],
        );
        assert!((cam.heading - h0 - 100.0 * ROTATE_PER_PIXEL).abs() < 1e-9);
        assert_eq!(cam.tilt, t0);

        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::Modifiers {
                    shift: true,
                    shortcut: false,
                },
                MapInput::Button {
                    button: Button::Right,
                    pressed: true,
                },
                MapInput::PointerMoved { x: 600.0, y: 250.0 },
                MapInput::Button {
                    button: Button::Right,
                    pressed: false,
                },
                MapInput::Modifiers {
                    shift: false,
                    shortcut: false,
                },
            ],
        );
        assert!((cam.tilt - (t0 - 50.0 * TILT_PER_PIXEL)).abs() < 1e-9);
    }

    #[test]
    fn wheel_zooms_about_the_pointer() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let d0 = cam.distance;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: 500.0, y: 300.0 },
                MapInput::WheelLines(1.0),
            ],
        );
        assert!(a.moved);
        assert!((cam.distance - d0 * ZOOM_PER_LINE).abs() < 1e-9);
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::WheelPixels(-PIXELS_PER_LINE)],
        );
        assert!((cam.distance - d0).abs() < 1e-9);
        let a = feed(&mut ctl, &mut cam, &[MapInput::WheelLines(f64::NAN)]);
        assert!(!a.moved);
    }

    #[test]
    fn keys_move_rotate_tilt_zoom_and_fit() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let start = cam;
        feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Up)]);
        assert!(cam.target.y > start.target.y, "heading 0 faces north");
        feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::RotateRight)]);
        assert!((cam.heading - KEY_ROTATE).abs() < 1e-9);
        feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::TiltDown)]);
        assert!((cam.tilt - (start.tilt - KEY_TILT)).abs() < 1e-9);
        feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::ZoomIn)]);
        assert!(cam.distance < start.distance);
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Fit)]);
        assert!(a.fit && !a.moved);
    }

    #[test]
    fn keys_with_shortcut_modifiers_leave_the_map_alone() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::Modifiers {
                    shift: false,
                    shortcut: true,
                },
                MapInput::Key(MapKey::Up),
                MapInput::Key(MapKey::TiltUp),
                MapInput::Key(MapKey::Fit),
            ],
        );
        assert_eq!(cam, before);
        assert!(!a.fit && !a.moved);
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::Modifiers {
                    shift: false,
                    shortcut: false,
                },
                MapInput::Key(MapKey::Up),
            ],
        );
        assert_ne!(cam, before);
    }

    #[test]
    fn open_in_editor_acts_with_its_modifier_held() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::Modifiers {
                    shift: false,
                    shortcut: true,
                },
                MapInput::Key(MapKey::OpenInEditor),
            ],
        );
        assert_eq!(a.key, Some(KeyAction::OpenInEditor));
        assert!(!a.moved && !a.fit);
        assert_eq!(cam, before);
    }

    #[test]
    fn focus_loss_ends_a_drag() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: 500.0, y: 300.0 },
                MapInput::Button {
                    button: Button::Left,
                    pressed: true,
                },
                MapInput::FocusLost,
            ],
        );
        let after = cam;
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::PointerMoved { x: 700.0, y: 300.0 }],
        );
        assert_eq!(cam, after);
    }

    #[test]
    fn framing_centres_the_city_in_the_map_rectangle() {
        let mut cam = MapCamera::default();
        cam.set_tilt(0.0);
        let (min, max) = (DVec2::ZERO, DVec2::new(400.0, 300.0));
        frame_in_rect(&mut cam, min, max, (1300, 600), MAP);
        assert_eq!(cam.viewport, DVec2::new(1300.0, 600.0));
        let centre = cam.project(((min + max) * 0.5).extend(0.0)).unwrap();
        let (mx, my) = MAP.centre();
        assert!(
            (centre.x - mx).abs() < 0.5 && (centre.y - my).abs() < 0.5,
            "{centre}"
        );
        // The corners of the city stay inside the map rectangle.
        for corner in [min, max, DVec2::new(min.x, max.y), DVec2::new(max.x, min.y)] {
            let p = cam.project(corner.extend(0.0)).unwrap();
            assert!(MAP.contains(p.x, p.y), "{p}");
        }
    }

    fn left(pressed: bool) -> MapInput {
        MapInput::Button {
            button: Button::Left,
            pressed,
        }
    }

    fn at(x: f64, y: f64) -> MapInput {
        MapInput::PointerMoved { x, y }
    }

    /// Press at `from`, move to `to`, release at `t_ms`: the click, if any.
    fn press_release(
        ctl: &mut MapController,
        cam: &mut MapCamera,
        from: (f64, f64),
        to: (f64, f64),
        t_ms: f64,
    ) -> Option<Click> {
        ctl.apply(at(from.0, from.1), cam, MAP, t_ms);
        ctl.apply(left(true), cam, MAP, t_ms);
        ctl.apply(at(to.0, to.1), cam, MAP, t_ms);
        ctl.apply(left(false), cam, MAP, t_ms).click
    }

    #[test]
    fn a_short_press_is_a_click_and_a_longer_move_is_a_drag() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let c = press_release(&mut ctl, &mut cam, (500.0, 300.0), (503.0, 300.0), 0.0);
        assert_eq!(
            c,
            Some(Click {
                at: DVec2::new(500.0, 300.0),
                double: false
            })
        );
        // 4 px or more from the press is a drag, even if it comes back.
        let (mut ctl, mut cam) = (MapController::default(), camera());
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        ctl.apply(left(true), &mut cam, MAP, 0.0);
        ctl.apply(at(504.0, 300.0), &mut cam, MAP, 0.0);
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        assert_eq!(ctl.apply(left(false), &mut cam, MAP, 0.0).click, None);
        let before = cam;
        assert_eq!(
            press_release(&mut ctl, &mut cam, (500.0, 300.0), (560.0, 300.0), 0.0),
            None
        );
        assert_ne!(cam, before, "a drag pans");
    }

    #[test]
    fn click_slop_is_in_logical_pixels() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        ctl.set_scale(2.0);
        // 6 physical px at scale 2 is 3 logical px: still a click.
        assert!(press_release(&mut ctl, &mut cam, (500.0, 300.0), (506.0, 300.0), 0.0).is_some());
        // 8 physical px is 4 logical px: a drag.
        assert!(
            press_release(&mut ctl, &mut cam, (500.0, 300.0), (508.0, 300.0), 2000.0).is_none()
        );
        // Double-click distance too: 9 physical px apart is 4.5 logical.
        press_release(&mut ctl, &mut cam, (500.0, 300.0), (500.0, 300.0), 5000.0);
        let c = press_release(&mut ctl, &mut cam, (509.0, 300.0), (509.0, 300.0), 5100.0);
        assert!(c.unwrap().double);
    }

    #[test]
    fn two_clicks_close_in_time_and_place_make_a_double_click() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let p = (500.0, 300.0);
        let first = press_release(&mut ctl, &mut cam, p, p, 1000.0).unwrap();
        assert!(!first.double);
        let second = press_release(&mut ctl, &mut cam, (504.0, 303.0), (504.0, 303.0), 1500.0);
        assert!(second.unwrap().double, "500 ms and 5 px apart");
        // A third click starts a new pair.
        let third = press_release(&mut ctl, &mut cam, p, p, 1600.0).unwrap();
        assert!(!third.double);

        // Too late.
        let (mut ctl, mut cam) = (MapController::default(), camera());
        press_release(&mut ctl, &mut cam, p, p, 0.0);
        let late = press_release(&mut ctl, &mut cam, p, p, DOUBLE_CLICK_MS + 1.0).unwrap();
        assert!(!late.double);
        // ... but the late one can pair with the next.
        let next = press_release(&mut ctl, &mut cam, p, p, DOUBLE_CLICK_MS + 200.0).unwrap();
        assert!(next.double);

        // Too far apart.
        let (mut ctl, mut cam) = (MapController::default(), camera());
        press_release(&mut ctl, &mut cam, p, p, 0.0);
        let far = press_release(&mut ctl, &mut cam, (506.0, 300.0), (506.0, 300.0), 100.0);
        assert!(!far.unwrap().double);

        // A drag between the two clicks breaks the pair.
        let (mut ctl, mut cam) = (MapController::default(), camera());
        press_release(&mut ctl, &mut cam, p, p, 0.0);
        press_release(&mut ctl, &mut cam, p, (600.0, 300.0), 100.0);
        let after = press_release(&mut ctl, &mut cam, p, p, 200.0).unwrap();
        assert!(!after.double);
    }

    #[test]
    fn presses_outside_the_map_and_other_buttons_do_not_click() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        assert_eq!(
            press_release(&mut ctl, &mut cam, (50.0, 300.0), (50.0, 300.0), 0.0),
            None
        );
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        for button in [Button::Right, Button::Middle] {
            for pressed in [true, false] {
                let a = ctl.apply(MapInput::Button { button, pressed }, &mut cam, MAP, 0.0);
                assert_eq!(a.click, None);
            }
        }
        // Focus lost between press and release: no click.
        ctl.apply(left(true), &mut cam, MAP, 0.0);
        ctl.apply(MapInput::FocusLost, &mut cam, MAP, 0.0);
        assert_eq!(ctl.apply(left(false), &mut cam, MAP, 0.0).click, None);
    }

    #[test]
    fn side_buttons_step_through_history_over_the_map_only() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        let press = |b| MapInput::Button {
            button: b,
            pressed: true,
        };
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        let a = ctl.apply(press(Button::Back), &mut cam, MAP, 0.0);
        assert_eq!(a.nav, Some(NavKey::Back));
        let a = ctl.apply(press(Button::Forward), &mut cam, MAP, 0.0);
        assert_eq!(a.nav, Some(NavKey::Forward));
        // Releases do nothing; nor do presses outside the map.
        let a = ctl.apply(
            MapInput::Button {
                button: Button::Back,
                pressed: false,
            },
            &mut cam,
            MAP,
            0.0,
        );
        assert_eq!(a.nav, None);
        ctl.apply(at(50.0, 300.0), &mut cam, MAP, 0.0);
        assert_eq!(ctl.apply(press(Button::Back), &mut cam, MAP, 0.0).nav, None);
        assert_eq!(cam, before);
        assert!(!ctl.held(), "side buttons start no gesture");
    }

    #[test]
    fn hover_point_is_the_pointer_over_the_map_with_no_button_held() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        assert_eq!(ctl.hover_point(MAP), None);
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        assert_eq!(ctl.hover_point(MAP), Some(DVec2::new(500.0, 300.0)));
        ctl.apply(left(true), &mut cam, MAP, 0.0);
        assert_eq!(ctl.hover_point(MAP), None, "never while a button is held");
        ctl.apply(left(false), &mut cam, MAP, 0.0);
        assert!(ctl.hover_point(MAP).is_some());
        ctl.apply(at(50.0, 300.0), &mut cam, MAP, 0.0);
        assert_eq!(ctl.hover_point(MAP), None, "outside the map");
        ctl.apply(at(500.0, 300.0), &mut cam, MAP, 0.0);
        ctl.apply(MapInput::PointerLeft, &mut cam, MAP, 0.0);
        assert_eq!(ctl.hover_point(MAP), None, "left the window");
    }

    #[test]
    fn arrows_pan_until_a_building_has_focus_then_move_it() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let start = cam;
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Arrow(Dir::Up))]);
        assert!(a.moved && a.key.is_none());
        assert!(cam.target.y > start.target.y, "no focus: the arrow pans");
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::FocusNext)]);
        assert_eq!(a.key, Some(KeyAction::FocusNext));
        assert!(!a.moved && ctl.map_focus());
        let before = cam;
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Key(MapKey::Arrow(Dir::Left))],
        );
        assert_eq!(a.key, Some(KeyAction::Move(Dir::Left)));
        assert!(!a.moved);
        assert_eq!(cam, before, "with focus the arrow moves the focus only");
        // W A S D always pan.
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Left)]);
        assert!(a.moved && a.key.is_none());
        assert!(cam.target.x < before.target.x);
        // Esc clears the focus at once: the next arrow pans.
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Clear)]);
        assert_eq!(a.key, Some(KeyAction::Clear));
        assert!(!ctl.map_focus());
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Key(MapKey::Arrow(Dir::Down))],
        );
        assert!(a.moved && a.key.is_none());
        // The session's focus is the authority once a frame.
        ctl.set_map_focus(true);
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Key(MapKey::Arrow(Dir::Right))],
        );
        assert_eq!(a.key, Some(KeyAction::Move(Dir::Right)));
    }

    #[test]
    fn action_keys_ask_the_session_and_move_nothing() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        for (k, want) in [
            (MapKey::Select, KeyAction::Select),
            (MapKey::Up1, KeyAction::Up1),
            (MapKey::Toggle2d, KeyAction::Toggle2d),
            (MapKey::FocusNext, KeyAction::FocusNext),
            (MapKey::Clear, KeyAction::Clear),
        ] {
            let a = feed(&mut ctl, &mut cam, &[MapInput::Key(k)]);
            assert_eq!(a.key, Some(want), "{k:?}");
            assert!(!a.moved && !a.fit && a.nav.is_none(), "{k:?}");
            assert!(k.once(), "{k:?} acts once per press");
        }
        assert_eq!(cam, before);
        for k in [
            MapKey::Up,
            MapKey::Arrow(Dir::Up),
            MapKey::ZoomIn,
            MapKey::Fit,
        ] {
            assert!(!k.once(), "{k:?} repeats");
        }
    }

    #[test]
    fn history_keys_act_although_alt_is_a_shortcut_and_others_do_not() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let alt = MapInput::Modifiers {
            shift: false,
            shortcut: true,
        };
        let a = feed(&mut ctl, &mut cam, &[alt, MapInput::Key(MapKey::Back)]);
        assert_eq!(a.nav, Some(NavKey::Back));
        let a = feed(&mut ctl, &mut cam, &[MapInput::Key(MapKey::Forward)]);
        assert_eq!(a.nav, Some(NavKey::Forward));
        for k in [
            MapKey::Select,
            MapKey::Up1,
            MapKey::Clear,
            MapKey::FocusNext,
            MapKey::Toggle2d,
            MapKey::Arrow(Dir::Up),
        ] {
            let a = feed(&mut ctl, &mut cam, &[MapInput::Key(k)]);
            assert_eq!(a, Applied::default(), "{k:?} with a shortcut held");
        }
        assert!(!ctl.map_focus(), "a Tab with Ctrl or Alt held is no Tab");
    }

    // Trackpad and touch gestures (#133).

    const CURVE: TiltCurve = TiltCurve {
        far: 3000.0,
        near: 30.0,
    };

    fn spot() -> DVec2 {
        DVec2::new(500.0, 300.0)
    }

    #[test]
    fn pan_pixels_move_the_ground_with_the_fingers() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let from = cam.ground_point(spot() - DVec2::new(30.0, -10.0)).unwrap();
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::PanPixels {
                dx: 30.0,
                dy: -10.0,
                at: spot(),
            }],
        );
        assert!(a.moved);
        assert!((cam.ground_point(spot()).unwrap() - from).length() < 1e-6);
        // Nothing to move: nothing. Over a panel it keeps panning (the
        // surface holds the pointer).
        let before = cam;
        assert!(
            feed(
                &mut ctl,
                &mut cam,
                &[MapInput::PanPixels {
                    dx: 5.0,
                    dy: 0.0,
                    at: DVec2::new(10.0, 10.0),
                }]
            )
            .moved
        );
        cam = before;
        for i in [
            MapInput::PanPixels {
                dx: 0.0,
                dy: 0.0,
                at: spot(),
            },
            MapInput::PanPixels {
                dx: f64::NAN,
                dy: 0.0,
                at: spot(),
            },
        ] {
            assert!(!feed(&mut ctl, &mut cam, &[i]).moved, "{i:?}");
        }
        assert_eq!(cam, before);
    }

    #[test]
    fn pinch_zooms_about_the_fingers() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let d = cam.distance;
        let g = cam.ground_point(spot()).unwrap();
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Pinch {
                scale: 2.0,
                at: spot(),
            }],
        );
        assert!(a.moved);
        assert!(
            (cam.distance - d / 2.0).abs() < 1e-9,
            "spread fingers zoom in"
        );
        assert!((cam.ground_point(spot()).unwrap() - g).length() < 1e-6);
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Pinch {
                scale: 0.5,
                at: spot(),
            }],
        );
        assert!((cam.distance - d).abs() < 1e-9);
        for scale in [0.0, -1.0, 1.0, f64::INFINITY] {
            let a = feed(&mut ctl, &mut cam, &[MapInput::Pinch { scale, at: spot() }]);
            assert!(!a.moved, "{scale}");
        }
    }

    #[test]
    fn pinch_pixels_zoom_in_when_up_and_scale_with_the_display() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let d = cam.distance;
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::PinchPixels {
                dy: -PINCH_PIXELS_PER_E,
                at: spot(),
            }],
        );
        assert!((cam.distance - d / std::f64::consts::E).abs() < 1e-6);
        // At scale 2 the same physical pixels are half the movement.
        let (mut ctl2, mut cam2) = (MapController::default(), camera());
        ctl2.set_scale(2.0);
        feed(
            &mut ctl2,
            &mut cam2,
            &[MapInput::PinchPixels {
                dy: -2.0 * PINCH_PIXELS_PER_E,
                at: spot(),
            }],
        );
        assert!((cam2.distance - cam.distance).abs() < 1e-6);
    }

    #[test]
    fn twist_turns_the_map_with_the_fingers_about_them() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let (h, g) = (cam.heading, cam.ground_point(spot()).unwrap());
        let a = feed(
            &mut ctl,
            &mut cam,
            &[MapInput::Twist {
                radians: 0.3,
                at: spot(),
            }],
        );
        assert!(a.moved);
        // The map turns clockwise with the fingers: the camera the other way.
        let turned = crate::nav::pose::heading_delta(h, cam.heading);
        assert!((turned + 0.3).abs() < 1e-9, "{turned}");
        assert!((cam.ground_point(spot()).unwrap() - g).length() < 1e-6);
        assert!(!ctl.user_tilt(), "a twist is no tilt");
    }

    #[test]
    fn tilt_pixels_tilt_like_shift_right_drag_and_count_as_by_hand() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let t = cam.tilt;
        let a = feed(&mut ctl, &mut cam, &[MapInput::TiltPixels(50.0)]);
        assert!(a.moved);
        assert!((cam.tilt - (t + 50.0 * TILT_PER_PIXEL)).abs() < 1e-12);
        assert!(ctl.user_tilt());
    }

    #[test]
    fn taps_select_go_up_and_fit() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let before = cam;
        let tap = |fingers, double| MapInput::Tap {
            fingers,
            at: spot(),
            double,
        };
        let a = feed(&mut ctl, &mut cam, &[tap(1, false)]);
        assert_eq!(
            a.click,
            Some(Click {
                at: spot(),
                double: false
            })
        );
        assert!(a.focus && !a.moved);
        let a = feed(&mut ctl, &mut cam, &[tap(1, true)]);
        assert_eq!(
            a.click,
            Some(Click {
                at: spot(),
                double: true
            })
        );
        let a = feed(&mut ctl, &mut cam, &[tap(2, false)]);
        assert_eq!(a.key, Some(KeyAction::Up1));
        assert!(a.click.is_none());
        let a = feed(&mut ctl, &mut cam, &[tap(3, false)]);
        assert!(a.fit);
        let a = feed(&mut ctl, &mut cam, &[tap(4, false)]);
        assert!(!a.fit && a.key.is_none() && a.click.is_none());
        let outside = MapInput::Tap {
            fingers: 1,
            at: DVec2::new(10.0, 10.0),
            double: false,
        };
        assert_eq!(feed(&mut ctl, &mut cam, &[outside]), Applied::default());
        assert_eq!(cam, before, "taps never move the camera themselves");
    }

    #[test]
    fn a_click_during_momentum_scroll_still_selects() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let p = spot();
        let mut inputs = vec![MapInput::PointerMoved { x: p.x, y: p.y }];
        for i in 0..5 {
            inputs.push(MapInput::PanPixels {
                dx: 0.0,
                dy: -8.0 / f64::from(i + 1),
                at: p,
            });
        }
        inputs.push(MapInput::Button {
            button: Button::Left,
            pressed: true,
        });
        inputs.push(MapInput::PanPixels {
            dx: 0.0,
            dy: -0.5,
            at: p,
        });
        inputs.push(MapInput::Button {
            button: Button::Left,
            pressed: false,
        });
        let a = feed(&mut ctl, &mut cam, &inputs);
        assert_eq!(
            a.click,
            Some(Click {
                at: p,
                double: false
            })
        );
    }

    #[test]
    fn tilt_follows_every_zoom_until_tilted_by_hand() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        ctl.set_tilt_curve(Some(CURVE));
        let p = spot();
        let zooms = [
            MapInput::WheelLines(3.0),
            MapInput::WheelPixels(-80.0),
            MapInput::Pinch { scale: 1.5, at: p },
            MapInput::PinchPixels { dy: 40.0, at: p },
            MapInput::Key(MapKey::ZoomIn),
            MapInput::Key(MapKey::ZoomOut),
        ];
        feed(
            &mut ctl,
            &mut cam,
            &[MapInput::PointerMoved { x: p.x, y: p.y }],
        );
        for z in zooms {
            let before = cam.tilt;
            feed(&mut ctl, &mut cam, &[z]);
            let want = CURVE.tilt_for(cam.distance);
            // Toward the curve, at most one step per zoom.
            assert!((cam.tilt - before).abs() <= FOLLOW_STEP + 1e-12, "{z:?}");
            assert!(
                (cam.tilt - want).abs() <= (before - want).abs() + 1e-12,
                "{z:?}"
            );
        }
        // Small steps settle on the curve.
        for _ in 0..40 {
            feed(
                &mut ctl,
                &mut cam,
                &[MapInput::Pinch {
                    scale: 1.0001,
                    at: p,
                }],
            );
        }
        assert!((cam.tilt - CURVE.tilt_for(cam.distance)).abs() < 1e-3);
        // Closer is lower (more tilted away from straight down).
        let far_tilt = cam.tilt;
        feed(&mut ctl, &mut cam, &[MapInput::WheelLines(10.0)]);
        assert!(cam.tilt >= far_tilt);
        // Any tilt by hand ends it for good.
        for by_hand in [
            vec![MapInput::Key(MapKey::TiltUp)],
            vec![MapInput::Key(MapKey::TiltDown)],
            vec![MapInput::TiltPixels(-10.0)],
            vec![
                MapInput::Modifiers {
                    shift: true,
                    shortcut: false,
                },
                MapInput::Button {
                    button: Button::Right,
                    pressed: true,
                },
                MapInput::PointerMoved {
                    x: p.x,
                    y: p.y + 20.0,
                },
                MapInput::Button {
                    button: Button::Right,
                    pressed: false,
                },
            ],
        ] {
            let mut ctl = MapController::default();
            let mut cam = camera();
            ctl.set_tilt_curve(Some(CURVE));
            let mut inputs = vec![MapInput::PointerMoved { x: p.x, y: p.y }];
            inputs.extend(by_hand.iter().copied());
            feed(&mut ctl, &mut cam, &inputs);
            assert!(ctl.user_tilt() && ctl.auto_tilt().is_none(), "{by_hand:?}");
            let set = cam.tilt;
            feed(
                &mut ctl,
                &mut cam,
                &[
                    MapInput::Modifiers {
                        shift: false,
                        shortcut: false,
                    },
                    MapInput::PointerMoved { x: p.x, y: p.y },
                    MapInput::WheelLines(4.0),
                    MapInput::Pinch { scale: 3.0, at: p },
                ],
            );
            assert_eq!(
                cam.tilt, set,
                "{by_hand:?}: tilt stays where the user put it"
            );
        }
    }

    #[test]
    fn rotate_and_pan_do_not_count_as_tilting() {
        let (mut ctl, mut cam) = (MapController::default(), camera());
        ctl.set_tilt_curve(Some(CURVE));
        let p = spot();
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: p.x, y: p.y },
                MapInput::Button {
                    button: Button::Right,
                    pressed: true,
                },
                MapInput::PointerMoved {
                    x: p.x + 40.0,
                    y: p.y + 40.0,
                },
                MapInput::Button {
                    button: Button::Right,
                    pressed: false,
                },
                MapInput::Key(MapKey::RotateLeft),
                MapInput::PanPixels {
                    dx: 10.0,
                    dy: 10.0,
                    at: p,
                },
            ],
        );
        assert!(!ctl.user_tilt());
        assert_eq!(ctl.auto_tilt(), Some(CURVE));
    }

    #[test]
    fn no_tilt_change_in_2d_or_without_a_curve() {
        let p = spot();
        let (mut ctl, mut cam) = (MapController::default(), camera());
        let t = cam.tilt;
        feed(
            &mut ctl,
            &mut cam,
            &[
                MapInput::PointerMoved { x: p.x, y: p.y },
                MapInput::WheelLines(3.0),
            ],
        );
        assert_eq!(cam.tilt, t, "no city, no curve");
        ctl.set_tilt_curve(Some(CURVE));
        cam.projection = atlas_render::Projection::TopDown;
        feed(&mut ctl, &mut cam, &[MapInput::WheelLines(3.0)]);
        assert_eq!(cam.tilt, t, "2D draws no tilt");
    }
}
