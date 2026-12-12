//! Camera flights (SDD 4.4: "Camera flights last at most 900 ms").
//!
//! A [`Flight`] eases from one [`Pose`] to another: the target moves in a
//! straight line on the ground, the distance in log space (so a zoom feels
//! even at every scale), the heading along the shorter arc. A flight over
//! ground wider than the view rises a little in the middle, so the way
//! there stays in view. It lands exactly on its end pose.

use std::f64::consts::PI;

use super::pose::{Pose, heading_delta};

/// The longest flight, ms (SDD 4.4).
pub const MAX_FLIGHT_MS: f64 = 900.0;
/// The shortest flight that moves at all, ms. Assumed (story #129: the SDD
/// gives no minimum flight time or easing curve); chosen so a small move
/// still reads as motion.
pub const MIN_FLIGHT_MS: f64 = 250.0;
/// Every flight's duration is multiplied by this. Reduced motion (M6,
/// SDD 17.4) sets it to 0: the camera then jumps.
pub const FLIGHT_TIME_SCALE: f64 = 1.0;

/// A flight in progress or to come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flight {
    pub from: Pose,
    pub to: Pose,
    pub start_ms: f64,
    pub duration_ms: f64,
}

impl Flight {
    /// A flight from `from` to `to` starting at `start_ms`, as long as its
    /// travel asks for ([`duration_ms`]).
    #[must_use]
    pub fn new(from: Pose, to: Pose, start_ms: f64) -> Flight {
        Flight {
            from,
            to,
            start_ms,
            duration_ms: duration_ms(&from, &to) * FLIGHT_TIME_SCALE,
        }
    }

    /// The pose at `now_ms` and whether the flight is over. At or after the
    /// end it is exactly `to`.
    #[must_use]
    pub fn at(&self, now_ms: f64) -> (Pose, bool) {
        let t = if self.duration_ms > 0.0 {
            (now_ms - self.start_ms) / self.duration_ms
        } else {
            1.0
        };
        // Also a NaN time: land.
        if t.is_nan() || t >= 1.0 {
            return (self.to, true);
        }
        let t = t.max(0.0);
        let e = ease(t);
        let (a, b) = (&self.from, &self.to);
        let ln = |d: f64| d.max(1e-9).ln();
        let distance = (ln(a.distance) + (ln(b.distance) - ln(a.distance)) * e).exp()
            * (1.0 + hop(a, b) * (PI * e).sin());
        let pose = Pose {
            target: a.target + (b.target - a.target) * e,
            distance,
            heading: (a.heading + heading_delta(a.heading, b.heading) * e)
                .rem_euclid(std::f64::consts::TAU),
            tilt: a.tilt + (b.tilt - a.tilt) * e,
        };
        (pose, false)
    }

    /// When the flight ends, ms.
    #[must_use]
    pub fn end_ms(&self) -> f64 {
        self.start_ms + self.duration_ms
    }
}

/// Cubic ease-in-out: 0 at 0, 1 at 1, flat at both ends.
#[must_use]
pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Ground travel in distances of the nearer end: how many views the target
/// crosses, roughly.
fn ground_travel(a: &Pose, b: &Pose) -> f64 {
    a.target.distance(b.target) / a.distance.min(b.distance).max(1e-9)
}

/// How much higher than the straight log path the middle of the flight is,
/// as a share of the distance: none for a move within a view, up to half
/// again for a long one.
fn hop(a: &Pose, b: &Pose) -> f64 {
    let views = a.target.distance(b.target) / a.distance.max(b.distance).max(1e-9);
    ((views - 1.0) * 0.1).clamp(0.0, 0.5)
}

/// How long a flight from `a` to `b` lasts, ms: [`MIN_FLIGHT_MS`] for a
/// small move, growing with the ground crossed, the zoom and the turn, and
/// never more than [`MAX_FLIGHT_MS`]. 0 when the poses are the same.
#[must_use]
pub fn duration_ms(a: &Pose, b: &Pose) -> f64 {
    if a.same_place(b) {
        return 0.0;
    }
    let ground = ground_travel(a, b).ln_1p();
    let zoom = (b.distance.max(1e-9) / a.distance.max(1e-9)).ln().abs() * 0.5;
    let turn = heading_delta(a.heading, b.heading).abs() / PI + (b.tilt - a.tilt).abs();
    let travel = ground + zoom + turn;
    if !travel.is_finite() {
        return MAX_FLIGHT_MS;
    }
    (MIN_FLIGHT_MS + 200.0 * travel).clamp(MIN_FLIGHT_MS, MAX_FLIGHT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec2;

    fn pose(x: f64, d: f64, heading_deg: f64) -> Pose {
        Pose {
            target: DVec2::new(x, 0.0),
            distance: d,
            heading: heading_deg.to_radians(),
            tilt: 0.5,
        }
    }

    #[test]
    fn duration_stays_within_the_bounds() {
        let a = pose(0.0, 100.0, 0.0);
        let cases = [
            pose(0.5, 100.0, 0.0),
            pose(1e9, 100.0, 0.0),
            pose(0.0, 1e7, 0.0),
            pose(0.0, 1.0, 180.0),
            pose(1e12, 1.0, 90.0),
        ];
        for b in cases {
            let d = duration_ms(&a, &b);
            assert!((MIN_FLIGHT_MS..=MAX_FLIGHT_MS).contains(&d), "{b:?}: {d}");
        }
        assert_eq!(duration_ms(&a, &a), 0.0);
        // Farther goes longer, up to the cap.
        assert!(
            duration_ms(&a, &pose(300.0, 100.0, 0.0)) > duration_ms(&a, &pose(30.0, 100.0, 0.0))
        );
        assert_eq!(duration_ms(&a, &pose(1e9, 1.0, 0.0)), MAX_FLIGHT_MS);
    }

    #[test]
    fn easing_end_points() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-12);
        // Flat at the ends: the first and last hundredth move little.
        assert!(ease(0.01) < 1e-5);
        assert!(1.0 - ease(0.99) < 1e-5);
        let mut last = 0.0;
        for i in 1..=100 {
            let v = ease(f64::from(i) / 100.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn starts_at_from_and_lands_exactly_on_to() {
        let a = pose(0.0, 100.0, 10.0);
        let b = Pose {
            target: DVec2::new(1e9 + 0.125, -7.0),
            distance: 3.0,
            heading: 2.0,
            tilt: 0.1,
        };
        let f = Flight::new(a, b, 1000.0);
        assert!(f.duration_ms <= MAX_FLIGHT_MS);
        let (p, done) = f.at(1000.0);
        assert!(!done);
        assert!(p.same_place(&a), "{p:?}");
        let (p, done) = f.at(f.end_ms());
        assert!(done);
        assert_eq!(p, b);
        assert_eq!(f.at(f.end_ms() + 1e6), (b, true));
        // Before the start it waits at the start.
        assert!(f.at(0.0).0.same_place(&a));
    }

    #[test]
    fn heading_wraps_the_short_way() {
        let f = Flight::new(pose(0.0, 100.0, 350.0), pose(0.0, 100.0, 10.0), 0.0);
        let mut max_turn: f64 = 0.0;
        let steps = 60;
        for i in 0..=steps {
            let (p, _) = f.at(f.duration_ms * f64::from(i) / f64::from(steps));
            let from_start = heading_delta(350f64.to_radians(), p.heading);
            assert!(
                (-1e-9..=20f64.to_radians() + 1e-9).contains(&from_start),
                "{p:?}"
            );
            max_turn = max_turn.max(from_start);
        }
        assert!((max_turn - 20f64.to_radians()).abs() < 1e-9);
    }

    #[test]
    fn distance_moves_in_log_space() {
        let f = Flight::new(pose(0.0, 10.0, 0.0), pose(0.0, 1000.0, 0.0), 0.0);
        let (mid, _) = f.at(f.start_ms + f.duration_ms / 2.0);
        // Half way in time is half way in log distance: 100, not 505.
        assert!((mid.distance - 100.0).abs() < 1e-6, "{mid:?}");
    }

    #[test]
    fn a_long_flight_rises_in_the_middle_and_a_short_one_does_not() {
        let near = Flight::new(pose(0.0, 100.0, 0.0), pose(50.0, 100.0, 0.0), 0.0);
        let (mid, _) = near.at(near.duration_ms / 2.0);
        assert!((mid.distance - 100.0).abs() < 1e-9);
        let far = Flight::new(pose(0.0, 100.0, 0.0), pose(5000.0, 100.0, 0.0), 0.0);
        let (mid, _) = far.at(far.duration_ms / 2.0);
        assert!(mid.distance > 120.0, "{mid:?}");
    }

    #[test]
    fn a_zero_length_flight_is_over_at_once() {
        let a = pose(1.0, 2.0, 3.0);
        let f = Flight::new(a, a, 5.0);
        assert_eq!(f.duration_ms, 0.0);
        assert_eq!(f.at(5.0), (a, true));
    }
}
