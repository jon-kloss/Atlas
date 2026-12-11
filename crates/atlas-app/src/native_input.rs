//! Native input for the map rectangle in docked layout (decision 0009).
//!
//! In docked layout no webview covers the map, so pointer, wheel and key
//! events over it arrive as native window events (read from tao in
//! `shell.rs`). They are turned into [`MapInput`] and applied to the camera
//! here, following the controls in SDD 17.2.
//!
//! Follow-up: story #12 builds the shared input queue for overlay layout.
//! Once it is merged these events should feed that queue instead of the
//! camera directly, so both layouts share one controller.

use atlas_render::MapCamera;
use glam::DVec2;

use crate::layout::PxRect;

/// Mouse buttons the map uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Keys the map uses (SDD 17.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapKey {
    Up,
    Down,
    Left,
    Right,
    ZoomIn,
    ZoomOut,
    RotateLeft,
    RotateRight,
    TiltUp,
    TiltDown,
    Fit,
}

/// One input event, in physical pixels relative to the window's client area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MapInput {
    PointerMoved {
        x: f64,
        y: f64,
    },
    PointerLeft,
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
}

/// Zoom factor per wheel line (below 1 moves closer).
pub const ZOOM_PER_LINE: f64 = 0.85;
/// Pixels of trackpad scroll that count as one wheel line.
pub const PIXELS_PER_LINE: f64 = 40.0;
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

/// What a pointer drag does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drag {
    Pan,
    Rotate,
    Tilt,
}

/// The pointer and button state between events, and the camera gestures it
/// produces.
#[derive(Clone, Debug, Default)]
pub struct MapController {
    pointer: Option<DVec2>,
    drag: Option<Drag>,
    shift: bool,
    shortcut: bool,
}

/// What applying one input did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// The camera changed.
    pub moved: bool,
    /// The user asked to frame everything (middle click or Home).
    pub fit: bool,
    /// The map should take keyboard focus (a press inside it).
    pub focus: bool,
}

impl MapController {
    /// Applies one input to `camera`. Presses only start gestures inside
    /// `map`; a drag that began inside keeps going when the pointer leaves.
    /// Keys always act: they only reach the native window when the map has
    /// focus.
    pub fn apply(&mut self, input: MapInput, camera: &mut MapCamera, map: PxRect) -> Applied {
        let mut out = Applied::default();
        match input {
            MapInput::PointerMoved { x, y } => {
                let to = DVec2::new(x, y);
                if let (Some(from), Some(drag)) = (self.pointer, self.drag) {
                    let d = to - from;
                    match drag {
                        Drag::Pan => camera.pan_screen(from, to),
                        Drag::Rotate => camera.rotate(d.x * ROTATE_PER_PIXEL),
                        Drag::Tilt => camera.set_tilt(camera.tilt + d.y * TILT_PER_PIXEL),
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
                        Button::Left => self.drag = Some(Drag::Pan),
                        Button::Right => {
                            self.drag = Some(if self.shift { Drag::Tilt } else { Drag::Rotate });
                        }
                        Button::Middle => out.fit = true,
                    }
                } else if !pressed {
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
            MapInput::WheelLines(lines) => out.moved = self.zoom(camera, map, lines),
            MapInput::WheelPixels(px) => out.moved = self.zoom(camera, map, px / PIXELS_PER_LINE),
            MapInput::Key(_) if self.shortcut => {}
            MapInput::Key(key) => {
                let (cx, cy) = map.centre();
                let centre = DVec2::new(cx, cy);
                let step = visible_height(camera) * KEY_PAN_FRACTION;
                match key {
                    MapKey::Up => camera.pan_view(0.0, step),
                    MapKey::Down => camera.pan_view(0.0, -step),
                    MapKey::Left => camera.pan_view(-step, 0.0),
                    MapKey::Right => camera.pan_view(step, 0.0),
                    MapKey::ZoomIn => camera.zoom_about(centre, KEY_ZOOM),
                    MapKey::ZoomOut => camera.zoom_about(centre, 1.0 / KEY_ZOOM),
                    MapKey::RotateLeft => camera.rotate(-KEY_ROTATE),
                    MapKey::RotateRight => camera.rotate(KEY_ROTATE),
                    MapKey::TiltUp => camera.set_tilt(camera.tilt + KEY_TILT),
                    MapKey::TiltDown => camera.set_tilt(camera.tilt - KEY_TILT),
                    MapKey::Fit => out.fit = true,
                }
                out.moved = key != MapKey::Fit;
            }
            MapInput::Modifiers { shift, shortcut } => {
                self.shift = shift;
                self.shortcut = shortcut;
            }
            MapInput::FocusLost => {
                self.drag = None;
                self.shift = false;
                self.shortcut = false;
            }
        }
        out
    }

    fn zoom(&self, camera: &mut MapCamera, map: PxRect, lines: f64) -> bool {
        if !lines.is_finite() || lines == 0.0 {
            return false;
        }
        let Some(p) = self.pointer.filter(|p| map.contains(p.x, p.y)) else {
            return false;
        };
        camera.zoom_about(p, ZOOM_PER_LINE.powf(lines));
        true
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
            last = ctl.apply(*i, cam, MAP);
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
}
