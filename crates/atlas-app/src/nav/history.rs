//! View history (SDD 10: "Back and forward through every place visited,
//! like a browser").
//!
//! What counts as a place is not in the SDD; assumed (story #129): the end
//! of a flight, a selection change, and a rest of one second after a manual
//! move of more than half a view. 200 entries each way.

use atlas_api::NodeId;
use atlas_render::MapCamera;

use super::pose::Pose;

/// Most places kept behind and ahead.
pub const HISTORY_CAP: usize = 200;
/// A manual move counts as a place once the camera rested this long, ms.
pub const REST_MS: f64 = 1000.0;

/// A place: where the camera was and what was selected.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub pose: Pose,
    pub selection: Option<NodeId>,
}

impl Place {
    fn same(&self, other: &Place) -> bool {
        self.selection == other.selection && self.pose.same_place(&other.pose)
    }
}

/// Back and forward lists around the current place.
#[derive(Clone, Debug, Default)]
pub struct ViewHistory {
    back: Vec<Place>,
    forward: Vec<Place>,
    current: Option<Place>,
}

fn push_capped(v: &mut Vec<Place>, p: Place) {
    if v.len() >= HISTORY_CAP {
        v.remove(0);
    }
    v.push(p);
}

impl ViewHistory {
    /// Records a new place: the current one goes on the back list and the
    /// forward list is cleared. The same place again records nothing.
    pub fn record(&mut self, place: Place) {
        if self.current.as_ref().is_some_and(|c| c.same(&place)) {
            return;
        }
        if let Some(c) = self.current.take() {
            push_capped(&mut self.back, c);
        }
        self.current = Some(place);
        self.forward.clear();
    }

    /// Makes `place` the current place if there is none yet (the place a
    /// first navigation starts from).
    pub fn start_at(&mut self, place: Place) {
        if self.current.is_none() {
            self.current = Some(place);
        }
    }

    /// Steps back: `here` (where the view is now) goes on the forward list
    /// and the previous place is returned and becomes current. `None` when
    /// there is nothing behind.
    pub fn back(&mut self, here: Place) -> Option<Place> {
        let p = self.back.pop()?;
        push_capped(&mut self.forward, here);
        self.current = Some(p.clone());
        Some(p)
    }

    /// Steps forward, the mirror of [`ViewHistory::back`].
    pub fn forward(&mut self, here: Place) -> Option<Place> {
        let p = self.forward.pop()?;
        push_capped(&mut self.back, here);
        self.current = Some(p.clone());
        Some(p)
    }

    #[must_use]
    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    #[must_use]
    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }

    #[must_use]
    pub fn current(&self) -> Option<&Place> {
        self.current.as_ref()
    }

    /// Forgets everything (another repository was opened).
    pub fn clear(&mut self) {
        *self = ViewHistory::default();
    }
}

/// Watches manual camera moves for the "rest after a move of more than half
/// a view" rule. Checked lazily, at the next frame or command, so an idle
/// app stays idle.
#[derive(Clone, Copy, Debug, Default)]
pub struct RestWatch {
    /// The pose before the first move of the current manual gesture.
    anchor: Option<Pose>,
    last_move_ms: f64,
}

impl RestWatch {
    /// The user moved the camera at `now_ms`; `before` is the pose before
    /// that input.
    pub fn moved(&mut self, before: Pose, now_ms: f64) {
        if self.anchor.is_none() {
            self.anchor = Some(before);
        }
        self.last_move_ms = now_ms;
    }

    /// Whether a manual move is waiting for its rest.
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.anchor.is_some()
    }

    /// At `now_ms`, with the camera as it is: `true` once when the camera
    /// has rested [`REST_MS`] after a manual move of more than half a view.
    /// A move that rested but was too small is forgotten.
    pub fn rested(&mut self, camera: &MapCamera, now_ms: f64) -> bool {
        let Some(anchor) = self.anchor else {
            return false;
        };
        if now_ms - self.last_move_ms < REST_MS {
            return false;
        }
        self.anchor = None;
        far_move(&anchor, camera)
    }

    /// Forgets the gesture (a flight took over the camera).
    pub fn reset(&mut self) {
        self.anchor = None;
    }
}

/// Whether the view moved by more than half a view from `anchor`: the
/// target crossed half the shorter side of the view on the ground, or the
/// distance changed by more than a factor of two.
#[must_use]
pub fn far_move(anchor: &Pose, camera: &MapCamera) -> bool {
    let now = Pose::of(camera);
    let d = anchor.distance.max(now.distance);
    let cells_per_px = 2.0 * d * (camera.fov_y * 0.5).tan() / camera.viewport.y.max(1.0);
    let half_view = 0.5 * camera.viewport.min_element().max(1.0) * cells_per_px;
    anchor.target.distance(now.target) > half_view
        || (now.distance / anchor.distance).ln().abs() > std::f64::consts::LN_2
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    fn place(x: f64) -> Place {
        Place {
            pose: Pose {
                target: DVec2::new(x, 0.0),
                distance: 100.0,
                heading: 0.0,
                tilt: 0.5,
            },
            selection: None,
        }
    }

    #[test]
    fn back_and_forward_like_a_browser() {
        let mut h = ViewHistory::default();
        h.start_at(place(0.0));
        for x in [1.0, 2.0, 3.0] {
            h.record(place(x));
        }
        let mut seen = Vec::new();
        let mut here = place(3.0);
        while let Some(p) = h.back(here.clone()) {
            seen.push(p.pose.target.x);
            here = p;
        }
        assert_eq!(seen, [2.0, 1.0, 0.0]);
        let mut again = Vec::new();
        while let Some(p) = h.forward(here.clone()) {
            again.push(p.pose.target.x);
            here = p;
        }
        assert_eq!(again, [1.0, 2.0, 3.0]);
        // Back twice, then a new place: the forward list is gone.
        h.back(here.clone()).unwrap();
        h.back(place(2.0)).unwrap();
        assert_eq!(h.forward_len(), 2);
        h.record(place(9.0));
        assert_eq!(h.forward_len(), 0);
        assert_eq!(h.back(place(9.0)).unwrap().pose.target.x, 1.0);
    }

    #[test]
    fn the_same_place_twice_records_once() {
        let mut h = ViewHistory::default();
        h.record(place(1.0));
        h.record(place(1.0));
        h.record(place(2.0));
        assert_eq!(h.back_len(), 1);
        let mut sel = place(2.0);
        sel.selection = Some(NodeId("0000000000000001".into()));
        h.record(sel);
        assert_eq!(h.back_len(), 2, "a selection change is a new place");
    }

    #[test]
    fn capped_at_200() {
        let mut h = ViewHistory::default();
        for i in 0..500 {
            h.record(place(f64::from(i)));
        }
        assert_eq!(h.back_len(), HISTORY_CAP);
        let mut here = place(499.0);
        let mut last = None;
        while let Some(p) = h.back(here.clone()) {
            last = Some(p.pose.target.x);
            here = p;
        }
        assert_eq!(last, Some(299.0), "the oldest places went first");
        assert_eq!(h.forward_len(), HISTORY_CAP);
    }

    #[test]
    fn a_rest_after_a_long_move_counts_once() {
        let mut cam = MapCamera::default();
        let mut w = RestWatch::default();
        assert!(!w.rested(&cam, 0.0));
        w.moved(Pose::of(&cam), 0.0);
        cam.target.x += 10_000.0;
        w.moved(Pose::of(&cam), 500.0);
        assert!(!w.rested(&cam, 1400.0), "not still long enough");
        assert!(w.rested(&cam, 1500.0));
        assert!(!w.rested(&cam, 3000.0), "once");
    }

    #[test]
    fn a_short_move_is_not_a_place() {
        let mut cam = MapCamera::default();
        let mut w = RestWatch::default();
        w.moved(Pose::of(&cam), 0.0);
        cam.target.x += 1.0;
        assert!(!w.rested(&cam, 2000.0));
        assert!(!w.waiting());
        // Zooming in by more than two times is.
        w.moved(Pose::of(&cam), 3000.0);
        cam.distance /= 3.0;
        assert!(w.rested(&cam, 4000.0));
    }
}
