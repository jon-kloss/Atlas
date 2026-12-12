//! Select and hover with the pointer in the render loop (#131): the clicks
//! and side buttons the input controller recognised, the hover pick, the
//! pick answers into the session, and the session's selection and hover
//! into the renderer's highlight. Nothing here waits: picks are answered
//! on a later loop turn.

use atlas_api::NodeId;
use atlas_render::MapRenderer;

use super::MainThreadState;
use crate::layout::LayoutMode;
use crate::native_input::{Applied, Click, NavKey};
use crate::session::pick::{Hovering, Picker, Pointing};

/// The pointer part of the main thread's state.
#[derive(Default)]
pub(super) struct PointerGlue {
    pointing: Pointing,
    /// Clicks and side buttons since the last frame, in order.
    clicks: Vec<Click>,
    steps: Vec<NavKey>,
    /// The selection and hover last handed to the renderer.
    lit: (Option<NodeId>, Option<NodeId>),
    /// The debug-only picker for `--no-map` (no id buffer).
    #[cfg(debug_assertions)]
    cpu: crate::session::pick::CpuPicker,
}

impl PointerGlue {
    /// Notes what one input did: a click or side button to act on, and a
    /// camera move that makes the hover stale.
    pub fn note(&mut self, applied: &Applied) {
        if let Some(c) = applied.click {
            self.clicks.push(c);
        }
        if let Some(k) = applied.nav {
            self.steps.push(k);
        }
        if applied.moved || applied.fit {
            self.pointing.camera_moved();
        }
    }

    /// Picks are awaited: the loop must keep coming back for them.
    pub fn pending(&self) -> bool {
        self.pointing.pending()
    }
}

impl MainThreadState {
    /// The picker in force: the renderer, else (debug builds, `--no-map`
    /// with a laid-out city) the CPU fallback, else none.
    fn picker(&mut self) -> Option<&mut dyn Picker> {
        if let Some(map) = self.map.as_mut() {
            return Some(map as &mut dyn Picker);
        }
        #[cfg(debug_assertions)]
        if let Some(world) = self.session.nav().world().cloned() {
            self.pointer.cpu.set_view(Some(world), self.camera);
            return Some(&mut self.pointer.cpu as &mut dyn Picker);
        }
        None
    }

    /// Whether forwarded input has a use without a renderer: the CPU
    /// fallback picks from the laid-out city (debug builds only).
    pub(super) fn pointer_without_map(&self) -> bool {
        cfg!(debug_assertions) && self.map.is_none() && self.session.nav().world().is_some()
    }

    /// One frame of pointer work, after the input was applied: side
    /// buttons step through history, clicks and the hover ask picks, the
    /// answers that came select, zoom, go up or set the hover, and the
    /// highlight follows the session. Returns whether anything changed.
    pub(super) fn pointer_frame(&mut self) -> bool {
        let now = self.now_ms();
        let mut changed = false;
        for key in std::mem::take(&mut self.pointer.steps) {
            changed |= self.with_nav(|s, ctx| s.history_step(key, ctx));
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
    /// when they changed.
    fn sync_highlight(&mut self) -> bool {
        let s = self.session.state().snapshot();
        let now = (
            s.selection.as_ref().map(|n| n.id.clone()),
            s.hover.as_ref().map(|n| n.id.clone()),
        );
        if now == self.pointer.lit {
            return false;
        }
        let Some(map) = self.map.as_mut() else {
            self.pointer.lit = now;
            return false;
        };
        let data = map.snapshot().map(|snap| snap.data.clone());
        let pick = |id: &Option<NodeId>| {
            id.as_ref()
                .and_then(|id| self.session.highlight_of(id, data.as_deref()))
        };
        if now.0 != self.pointer.lit.0 {
            MapRenderer::set_selection(map, pick(&now.0));
        }
        if now.1 != self.pointer.lit.1 {
            MapRenderer::set_hover(map, pick(&now.1));
        }
        self.pointer.lit = now;
        true
    }
}
