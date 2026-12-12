//! The camera as the interface sees it (#124): a [`CameraSummary`] taken
//! from the map camera, published at most [`MAX_CAMERA_HZ`] times a second
//! and only when it moved by more than a small epsilon.

use atlas_api::CameraSummary;
use atlas_render::MapCamera;
use glam::DVec2;

/// Most `cameraChanged` events a second (#124): every event evaluates
/// script in each webview on the main thread.
pub const MAX_CAMERA_HZ: f64 = 30.0;
const MIN_INTERVAL_MS: f64 = 1000.0 / MAX_CAMERA_HZ;

/// A ground corner above the horizon is cut off this many target distances
/// from the target.
const HORIZON_CUT: f64 = 10.0;
/// Changes below these are not worth an event: cells, then radians.
const EPS_CELLS: f64 = 1e-3;
const EPS_RADIANS: f64 = 1e-4;

/// The summary of `camera`: target, heading, tilt and the ground under the
/// four screen corners (bottom-left, bottom-right, top-right, top-left).
pub fn summary(camera: &MapCamera) -> CameraSummary {
    let (w, h) = (camera.viewport.x, camera.viewport.y);
    let corners = [
        DVec2::new(0.0, h),
        DVec2::new(w, h),
        DVec2::new(w, 0.0),
        DVec2::new(0.0, 0.0),
    ];
    let far = camera.distance * HORIZON_CUT;
    let frame = corners.map(|c| {
        let ground = camera
            .ground_point(c)
            .filter(|p| p.is_finite() && p.distance(camera.target) <= far);
        let p = ground.unwrap_or_else(|| {
            // Above the horizon (or far beyond the view): cut off along the
            // ray's direction on the ground.
            let dir = camera.screen_ray(c).truncate();
            let dir = if dir.length_squared() > 0.0 {
                dir.normalize()
            } else {
                DVec2::ZERO
            };
            camera.target + dir * far
        });
        [p.x, p.y]
    });
    CameraSummary {
        centre: [camera.target.x, camera.target.y],
        heading: camera.heading,
        tilt: camera.tilt,
        frame,
    }
}

/// Whether `a` and `b` differ by more than the epsilons.
pub fn moved(a: &CameraSummary, b: &CameraSummary) -> bool {
    let cells = |p: [f64; 2], q: [f64; 2]| {
        (p[0] - q[0]).abs() > EPS_CELLS || (p[1] - q[1]).abs() > EPS_CELLS
    };
    cells(a.centre, b.centre)
        || (a.heading - b.heading).abs() > EPS_RADIANS
        || (a.tilt - b.tilt).abs() > EPS_RADIANS
        || a.frame.iter().zip(&b.frame).any(|(p, q)| cells(*p, *q))
}

/// Whether every number in `s` is finite.
pub fn is_finite(s: &CameraSummary) -> bool {
    s.centre
        .iter()
        .chain(s.frame.iter().flatten())
        .all(|v| v.is_finite())
        && s.heading.is_finite()
        && s.tilt.is_finite()
}

/// Decides when a camera summary is published: on a grid of slots
/// [`MAX_CAMERA_HZ`] a second, at most one per slot, so a frame a fraction
/// of a millisecond early does not push the event a whole frame later.
#[derive(Debug, Default)]
pub struct CameraThrottle {
    /// The earliest time of the next publish, ms on the caller's clock.
    next_ms: Option<f64>,
    /// A change was held back by the rate limit: a frame is needed later.
    pending: bool,
}

impl CameraThrottle {
    /// Called once per frame with the current summary and the last one
    /// published. Returns whether to publish `now` now.
    pub fn offer(
        &mut self,
        published: &CameraSummary,
        current: &CameraSummary,
        now_ms: f64,
    ) -> bool {
        if !moved(published, current) {
            self.pending = false;
            return false;
        }
        let due = self.next_ms.is_none_or(|next| now_ms >= next);
        if due {
            // Stay on the grid while publishing steadily; after a pause,
            // start a new grid from now.
            self.next_ms = Some(match self.next_ms {
                Some(next) if now_ms - next < MIN_INTERVAL_MS => next + MIN_INTERVAL_MS,
                _ => now_ms + MIN_INTERVAL_MS,
            });
        }
        self.pending = !due;
        due
    }

    /// A change is waiting for the rate limit: keep frames coming until it
    /// is published.
    pub fn pending(&self) -> bool {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_view_frame_is_the_viewport_on_the_ground() {
        let camera = MapCamera {
            target: DVec2::new(100.0, 50.0),
            tilt: 0.0,
            heading: 0.0,
            ..MapCamera::default()
        };
        let s = summary(&camera);
        assert_eq!(s.centre, [100.0, 50.0]);
        // Bottom-left is south-west of the target, top-right north-east.
        assert!(s.frame[0][0] < 100.0 && s.frame[0][1] < 50.0, "{s:?}");
        assert!(s.frame[2][0] > 100.0 && s.frame[2][1] > 50.0, "{s:?}");
        // Symmetric about the target.
        let mid = [
            (s.frame[0][0] + s.frame[2][0]) / 2.0,
            (s.frame[0][1] + s.frame[2][1]) / 2.0,
        ];
        assert!(
            (mid[0] - 100.0).abs() < 1e-6 && (mid[1] - 50.0).abs() < 1e-6,
            "{mid:?}"
        );
    }

    #[test]
    fn steep_tilt_keeps_every_corner_finite() {
        let camera = MapCamera {
            tilt: 70f64.to_radians(),
            ..MapCamera::default()
        };
        let s = summary(&camera);
        let far = camera.distance * HORIZON_CUT;
        for p in s.frame {
            assert!(p[0].is_finite() && p[1].is_finite());
            assert!(
                DVec2::from(p).distance(camera.target) <= far + 1e-6,
                "{p:?}"
            );
        }
    }

    #[test]
    fn tiny_changes_do_not_count() {
        let a = summary(&MapCamera::default());
        let mut b = a;
        b.centre[0] += EPS_CELLS / 2.0;
        b.heading += EPS_RADIANS / 2.0;
        assert!(!moved(&a, &b));
        b.centre[0] += EPS_CELLS;
        assert!(moved(&a, &b));
    }

    #[test]
    fn throttle_limits_the_rate_and_flags_held_changes() {
        let mut t = CameraThrottle::default();
        let a = CameraSummary::default();
        let b = CameraSummary { heading: 1.0, ..a };
        assert!(t.offer(&a, &b, 0.0));
        assert!(!t.pending());
        assert!(!t.offer(&b, &a, 10.0), "too soon");
        assert!(t.pending());
        assert!(t.offer(&b, &a, 40.0));
        assert!(!t.pending());
        assert!(!t.offer(&a, &a, 41.0), "still");
        assert!(!t.pending());
    }
}
