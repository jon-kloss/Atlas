//! Select and hover with the pointer in the render loop (#131), the map's
//! tilt that follows zoom (#133), and the map's keys (#132): the clicks, side buttons and keys the input
//! controller recognised, the hover pick, the
//! pick answers into the session, and the session's selection and hover
//! into the renderer's highlight. Nothing here waits: picks are answered
//! on a later loop turn.

use atlas_api::NodeId;
use atlas_render::MapRenderer;

use super::MainThreadState;
use crate::layout::LayoutMode;
use crate::native_input::{Applied, Click, KeyAction, NavKey};
use crate::session::pick::{Hovering, Picker, Pointing};

/// A history step or a key for the session, waiting for the frame.
#[derive(Clone, Copy, Debug)]
enum Pressed {
    Step(NavKey),
    Key(KeyAction),
}

/// The pointer part of the main thread's state.
#[derive(Default)]
pub(super) struct PointerGlue {
    pointing: Pointing,
    /// Clicks and side buttons since the last frame, in order.
    clicks: Vec<Click>,
    /// Side buttons, history keys and keys for the session (#132), in the
    /// order they were pressed.
    keys: Vec<Pressed>,
    /// The selection and hover last handed to the renderer, and the scene
    /// version they were looked up in (a node missing from one scene may
    /// be in the next).
    lit: (Option<NodeId>, Option<NodeId>),
    lit_version: Option<u64>,
    /// The camera the hover was last asked under: any move (a command, a
    /// fit, a reframe, not only input) makes the hover stale.
    hover_camera: Option<atlas_render::MapCamera>,
    /// The CPU picker, a test path for `--no-map` (no id buffer).
    cpu: crate::session::pick::CpuPicker,
}

impl PointerGlue {
    /// Notes what one input did: a click or side button to act on.
    pub fn note(&mut self, applied: &Applied) {
        if let Some(c) = applied.click {
            self.clicks.push(c);
        }
        if let Some(k) = applied.nav {
            self.keys.push(Pressed::Step(k));
        }
        if let Some(k) = applied.key {
            self.keys.push(Pressed::Key(k));
        }
    }

    /// Picks are awaited: the loop must keep coming back for them.
    pub fn pending(&self) -> bool {
        self.pointing.pending()
    }
}

impl MainThreadState {
    /// The picker in force: the renderer, else (`--no-map` with a laid-out
    /// city) the CPU test path, else none.
    fn picker(&mut self) -> Option<&mut dyn Picker> {
        if let Some(map) = self.map.as_mut() {
            return Some(map as &mut dyn Picker);
        }
        if !self.options.no_map {
            return None;
        }
        if let Some(world) = self.session.nav().world().cloned() {
            self.pointer.cpu.set_view(Some(world), self.camera);
            return Some(&mut self.pointer.cpu as &mut dyn Picker);
        }
        None
    }

    /// Whether forwarded input has a use without a renderer: with
    /// `--no-map` the CPU test path picks from the laid-out city.
    pub(super) fn pointer_without_map(&self) -> bool {
        self.options.no_map && self.map.is_none() && self.session.nav().world().is_some()
    }

    /// One frame of pointer work, after the input was applied: side
    /// buttons step through history, clicks and the hover ask picks, the
    /// answers that came select, zoom, go up or set the hover, and the
    /// highlight follows the session. Returns whether anything changed.
    pub(super) fn pointer_frame(&mut self) -> bool {
        let now = self.now_ms();
        let mut changed = false;
        self.tilt_frame();
        changed |= self.key_frame(now);
        if self.pointer.hover_camera != Some(self.camera) {
            self.pointer.hover_camera = Some(self.camera);
            self.pointer.pointing.camera_moved();
        }
        let clicks = std::mem::take(&mut self.pointer.clicks);
        let hovering = self.hovering();
        let mut pointing = std::mem::take(&mut self.pointer.pointing);
        let mut actions = Vec::new();
        let mut gone = None;
        if let Some(picker) = self.picker() {
            for c in clicks {
                pointing.click(picker, c.at, c.double);
            }
            gone = pointing.hover(picker, hovering, now);
            actions = pointing.take(picker);
        }
        self.pointer.pointing = pointing;
        for action in gone.into_iter().chain(actions) {
            changed |= self.with_nav(|s, ctx| s.pointer(action, Some(ctx), now));
        }
        changed |= self.session.flush_hover(now);
        changed | self.sync_highlight()
    }

    /// Side buttons and history keys (#131), and the keys for the session
    /// (#132): focus, select, zoom into, up, clear, 2D, in order. A key that panned the camera (an arrow with nothing to
    /// focus that way, or the focus kept in view) is a user move: it stops
    /// a flight and the orbit. The controller learns whether a building
    /// has the focus, so the next arrows move it.
    fn key_frame(&mut self, now: f64) -> bool {
        let mut changed = false;
        for pressed in std::mem::take(&mut self.pointer.keys) {
            if let Pressed::Key(KeyAction::OpenInEditor) = pressed {
                self.open_selection_in_editor();
                continue;
            }
            let before = self.camera;
            changed |= self.with_nav(|s, ctx| match pressed {
                Pressed::Step(k) => s.history_step(k, ctx),
                Pressed::Key(k) => s.key(k, ctx),
            });
            // Only arrow pans interrupt navigation. A zoom or history
            // cut already recorded its destination.
            if self.camera != before {
                if matches!(pressed, Pressed::Key(KeyAction::Move(_))) {
                    self.session.nav_user_moved(&before, now);
                }
                changed = true;
                if !self.user_camera {
                    self.user_camera = true;
                    self.update_wake();
                }
            }
        }
        self.controller
            .set_map_focus(self.session.focused().is_some());
        changed
    }

    /// Ctrl+Enter or Cmd+Enter while the map has the native key focus
    /// (docked layout, #146, #128): opens the selected file or symbol as the
    /// page's key does, on a thread of its own so the frame never waits for
    /// the launch. A failure is logged; the status area does not hear of it.
    fn open_selection_in_editor(&self) {
        use tauri::Manager;
        let Some(node) = self.session.state().snapshot().selection.clone() else {
            return;
        };
        if !matches!(
            node.kind,
            atlas_api::NodeKind::File | atlas_api::NodeKind::Symbol
        ) {
            return;
        }
        let app = self.window.app_handle();
        let settings = app.state::<crate::editor::Settings>().inner().clone();
        let launcher = app
            .try_state::<crate::editor::SharedLauncher>()
            .map_or_else(crate::editor::system_launcher, |l| l.inner().clone());
        let opened = node.id.parse().and_then(|id| {
            let paths = crate::api::node_paths(app)?;
            Ok((id, paths))
        });
        let (id, paths) = match opened {
            Ok(v) => v,
            Err(e) => {
                eprintln!("atlas-app: could not open in the editor: {}", e.message);
                return;
            }
        };
        let spawned = std::thread::Builder::new()
            .name("atlas-open-editor".into())
            .spawn(move || {
                let result = settings.selected().and_then(|editor| {
                    crate::editor::open_in_editor(
                        paths.as_ref(),
                        launcher.as_ref(),
                        &editor,
                        id,
                        None,
                        None,
                    )
                });
                if let Err(e) = result {
                    eprintln!("atlas-app: could not open in the editor: {}", e.message);
                }
            });
        if let Err(e) = spawned {
            eprintln!("atlas-app: could not open in the editor: {e}");
        }
    }

    /// Tilt follows zoom (#133): the controller and navigation get the
    /// curve for the city and view in force (computed again only when they
    /// change), and navigation drops it once the user tilted by hand.
    fn tilt_frame(&mut self) {
        let curve = self.with_nav(|s, ctx| s.nav_mut().tilt_curve(ctx.camera, ctx.view));
        self.controller.set_tilt_curve(curve);
        let auto = self.controller.auto_tilt();
        self.session.nav_mut().set_auto_tilt(auto);
    }

    /// Where the pointer hovers this frame, in the controller's pixels.
    fn hovering(&self) -> Hovering {
        if self.controller.held() || self.session.nav().flying() {
            return Hovering::Paused;
        }
        let map = if self.layout == LayoutMode::Docked {
            self.docked.map
        } else {
            let (w, h) = self.surface_size();
            let inset = self.map_rect((w, h));
            if inset.is_empty() {
                crate::layout::PxRect {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                }
            } else {
                inset
            }
        };
        match self.controller.hover_point(map) {
            Some(p) => Hovering::Over(p),
            None => Hovering::Away,
        }
    }

    /// Hands the session's selection and hover to the renderer's highlight
    /// when they or the scene changed. Called after the pointer's answers
    /// and again after the interface's commands, before drawing.
    pub(super) fn sync_highlight(&mut self) -> bool {
        let s = self.session.state().snapshot();
        let now = (
            s.selection.as_ref().map(|n| n.id.clone()),
            s.hover.as_ref().map(|n| n.id.clone()),
        );
        let Some(map) = self.map.as_mut() else {
            self.pointer.lit = now;
            return false;
        };
        let version = map.snapshot().map(|snap| snap.version);
        let rescan = version != self.pointer.lit_version;
        if now == self.pointer.lit && !rescan {
            return false;
        }
        self.pointer.lit_version = version;
        let label_id = |id: &NodeId| id.parse().ok().map(|n| n.0);
        map.set_label_focus(atlas_scene::Focus {
            selected: now.0.as_ref().and_then(label_id),
            hovered: now.1.as_ref().and_then(label_id),
        });
        let data = map.snapshot().map(|snap| snap.data.clone());
        let pick = |id: &Option<NodeId>| {
            id.as_ref()
                .and_then(|id| self.session.highlight_of(id, data.as_deref()))
        };
        if rescan || now.0 != self.pointer.lit.0 {
            MapRenderer::set_selection(map, pick(&now.0));
        }
        if rescan || now.1 != self.pointer.lit.1 {
            MapRenderer::set_hover(map, pick(&now.1));
        }
        self.pointer.lit = now;
        true
    }
}
