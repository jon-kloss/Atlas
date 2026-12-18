//! The animation clock (SDD 18.5 "Idle", 4.4 and 9 tweens, 17.4 reduced
//! motion).
//!
//! Every animation the map shows runs from one [`Animations`] value that
//! knows when each one ends, so the render loop can ask one question:
//! is anything still moving? When nothing is, the loop stops drawing.
//!
//! The clock never reads the time itself: every call takes `now_ms`, a
//! monotonic time in milliseconds from [`MonotonicClock`] (or a synthetic one
//! in tests). No GPU types here.

/// Lens and data changes tween over 400 ms (SDD 4.4 and 9).
pub const LENS_TWEEN_MS: f64 = 400.0;

/// The switch between the 3D and the 2D map takes 300 ms (#115).
pub const FLAT_TWEEN_MS: f64 = 300.0;

/// Names a timed animation registered with [`Animations::register`], such as
/// a camera flight. The caller chooses the number; registering the same id
/// again replaces its end time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnimId(pub u32);

/// A value moving from `from` to `to` between `start_ms` and `end_ms`, eased
/// in and out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tween {
    pub from: f32,
    pub to: f32,
    pub start_ms: f64,
    pub end_ms: f64,
}

impl Tween {
    /// The value at `now_ms`: `from` before the start, exactly `to` from the
    /// end on, eased (cubic in-out) between.
    #[must_use]
    pub fn value(&self, now_ms: f64) -> f32 {
        if now_ms >= self.end_ms {
            return self.to;
        }
        if now_ms <= self.start_ms {
            return self.from;
        }
        let k = ((now_ms - self.start_ms) / (self.end_ms - self.start_ms)) as f32;
        self.from + (self.to - self.from) * ease_in_out(k)
    }
}

/// Cubic ease in-out over `0..=1`.
#[must_use]
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        let u = -2.0 * t + 2.0;
        1.0 - u * u * u / 2.0
    }
}

/// Every running animation, and when each ends.
///
/// An animation counts as active until a frame sampled at or after its end
/// has been drawn ([`Animations::frame_drawn`]): the last frame therefore
/// always shows the end value and the image settles, whatever the frame rate.
#[derive(Debug, Clone, Default)]
pub struct Animations {
    lens: Option<Tween>,
    /// The lens blend when no tween runs.
    lens_rest: f32,
    /// 3D to 2D: 0 is the 3D map, 1 the flat 2D map.
    flat: Option<Tween>,
    flat_rest: f32,
    timed: Vec<(AnimId, f64)>,
    continuous: u32,
    reduced_motion: bool,
}

impl Animations {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The system's reduced-motion setting (SDD 17.4): transitions become
    /// cuts, drawn in one frame.
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = on;
        if on {
            // Finish a switch already in progress. Keep the final frame
            // pending until it has actually been drawn.
            for tween in self.lens.iter_mut().chain(&mut self.flat) {
                tween.end_ms = tween.start_ms;
            }
        }
    }

    #[must_use]
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Starts a lens blend from the value shown at `now_ms` to `to` (0.0 is
    /// lens set `a`, 1.0 set `b`) over [`LENS_TWEEN_MS`]. A switch during a
    /// blend starts from where the blend is. With reduced motion the blend
    /// snaps: one frame shows the end value.
    pub fn start_lens_blend(&mut self, now_ms: f64, to: f32) {
        let to = to.clamp(0.0, 1.0);
        let from = self.lens_blend(now_ms);
        let length = if self.reduced_motion {
            0.0
        } else {
            LENS_TWEEN_MS
        };
        self.lens = Some(Tween {
            from,
            to,
            start_ms: now_ms,
            end_ms: now_ms + length,
        });
    }

    /// The lens blend to draw at `now_ms`.
    #[must_use]
    pub fn lens_blend(&self, now_ms: f64) -> f32 {
        self.lens.map_or(self.lens_rest, |t| t.value(now_ms))
    }

    /// The lens blend the running tween ends on, or the resting one.
    #[must_use]
    pub fn lens_target(&self) -> f32 {
        self.lens.map_or(self.lens_rest, |t| t.to)
    }

    /// Starts the move from the flatness shown at `now_ms` to `to` (0.0 the
    /// 3D map, 1.0 the 2D map) over [`FLAT_TWEEN_MS`]. A switch during the
    /// move starts from where it is (eased in again from rest) and takes the
    /// share of the time the distance back needs. With reduced motion it
    /// cuts: one frame shows the end value.
    pub fn start_flat(&mut self, now_ms: f64, to: f32) {
        let to = to.clamp(0.0, 1.0);
        let from = self.flat(now_ms);
        let length = if self.reduced_motion {
            0.0
        } else {
            FLAT_TWEEN_MS * f64::from((to - from).abs())
        };
        self.flat = Some(Tween {
            from,
            to,
            start_ms: now_ms,
            end_ms: now_ms + length,
        });
    }

    /// Sets the flatness at once, without a move: for a map that opens in
    /// 2D (SDD 17.5 "Start in 2D", 17.3 low-power mode). Stops a running
    /// move.
    pub fn set_flat(&mut self, flat: f32) {
        self.flat = None;
        self.flat_rest = flat.clamp(0.0, 1.0);
    }

    /// The flatness to draw at `now_ms`.
    #[must_use]
    pub fn flat(&self, now_ms: f64) -> f32 {
        self.flat.map_or(self.flat_rest, |t| t.value(now_ms))
    }

    /// The flatness the running move ends on, or the resting one.
    #[must_use]
    pub fn flat_target(&self) -> f32 {
        self.flat.map_or(self.flat_rest, |t| t.to)
    }

    /// Registers a timed animation (a camera flight, a cross-fade) that ends
    /// at `until_ms`. Registering the same id again replaces its end.
    pub fn register(&mut self, id: AnimId, until_ms: f64) {
        match self.timed.iter_mut().find(|(i, _)| *i == id) {
            Some(entry) => entry.1 = until_ms,
            None => self.timed.push((id, until_ms)),
        }
    }

    /// Stops a timed animation before its end (the user took over).
    pub fn cancel(&mut self, id: AnimId) {
        self.timed.retain(|(i, _)| *i != id);
    }

    /// Starts an animation with no end (ribbon pulses): the map draws every
    /// frame until [`Animations::end_continuous`] is called as many times.
    pub fn begin_continuous(&mut self) {
        self.continuous = self.continuous.saturating_add(1);
    }

    pub fn end_continuous(&mut self) {
        self.continuous = self.continuous.saturating_sub(1);
    }

    /// Whether anything still moves, so another frame is needed. True from
    /// an animation's start until a frame at or after its end was drawn.
    #[must_use]
    pub fn active(&self, _now_ms: f64) -> bool {
        self.lens.is_some() || self.flat.is_some() || !self.timed.is_empty() || self.continuous > 0
    }

    /// The earliest end among the running tweens and timed animations, ms.
    /// `None` when none runs (continuous animations have no end).
    #[must_use]
    pub fn next_deadline(&self) -> Option<f64> {
        self.lens
            .map(|t| t.end_ms)
            .into_iter()
            .chain(self.flat.map(|t| t.end_ms))
            .chain(self.timed.iter().map(|&(_, end)| end))
            .min_by(f64::total_cmp)
    }

    /// A frame sampled at `drawn_at_ms` (the `now_ms` its values came from)
    /// was drawn: animations that ended by then are retired.
    pub fn frame_drawn(&mut self, drawn_at_ms: f64) {
        if let Some(t) = self.lens
            && drawn_at_ms >= t.end_ms
        {
            self.lens_rest = t.to;
            self.lens = None;
        }
        if let Some(t) = self.flat
            && drawn_at_ms >= t.end_ms
        {
            self.flat_rest = t.to;
            self.flat = None;
        }
        self.timed.retain(|&(_, end)| drawn_at_ms < end);
    }
}

/// Monotonic milliseconds for the animation clock: `std::time::Instant`
/// natively, `performance.now()` in a browser.
#[derive(Debug, Clone, Copy)]
pub struct MonotonicClock {
    #[cfg(not(target_arch = "wasm32"))]
    origin: std::time::Instant,
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl MonotonicClock {
    #[must_use]
    pub fn new() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            origin: std::time::Instant::now(),
        }
    }

    /// Milliseconds since this clock was made (natively) or since the page
    /// started (in a browser).
    #[must_use]
    pub fn now_ms(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.origin.elapsed().as_secs_f64() * 1e3
        }
        #[cfg(target_arch = "wasm32")]
        {
            web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_clock_is_inactive() {
        let a = Animations::new();
        assert!(!a.active(0.0));
        assert!(!a.active(1e9));
        assert_eq!(a.next_deadline(), None);
        assert_eq!(a.lens_blend(5.0), 0.0);
    }

    #[test]
    fn lens_blend_eases_and_ends_exactly() {
        let mut a = Animations::new();
        a.start_lens_blend(1000.0, 1.0);
        assert!(a.active(1000.0));
        assert_eq!(a.next_deadline(), Some(1400.0));
        assert_eq!(a.lens_blend(1000.0), 0.0);
        assert!((a.lens_blend(1200.0) - 0.5).abs() < 1e-6);
        // Eased: slow at both ends.
        assert!(a.lens_blend(1040.0) < 0.1);
        assert!(a.lens_blend(1360.0) > 0.9);
        let mut last = 0.0;
        for t in 1000..=1400 {
            let v = a.lens_blend(f64::from(t));
            assert!(v >= last, "monotonic at {t}");
            last = v;
        }
        assert_eq!(a.lens_blend(1400.0), 1.0);
        assert_eq!(a.lens_blend(1433.3), 1.0);
    }

    #[test]
    fn active_until_a_frame_at_the_end_is_drawn() {
        let mut a = Animations::new();
        a.start_lens_blend(0.0, 1.0);
        a.frame_drawn(399.9);
        assert!(a.active(400.0), "the end value was not drawn yet");
        a.frame_drawn(400.0);
        assert!(!a.active(400.0));
        assert_eq!(a.lens_blend(10_000.0), 1.0);
        assert_eq!(a.lens_target(), 1.0);
    }

    #[test]
    fn switch_during_a_blend_starts_from_the_shown_value() {
        let mut a = Animations::new();
        a.start_lens_blend(0.0, 1.0);
        let mid = a.lens_blend(200.0);
        a.start_lens_blend(200.0, 0.0);
        assert_eq!(a.lens_blend(200.0), mid);
        assert_eq!(a.next_deadline(), Some(600.0));
        a.frame_drawn(600.0);
        assert_eq!(a.lens_blend(700.0), 0.0);
    }

    #[test]
    fn reduced_motion_snaps_in_one_frame() {
        let mut a = Animations::new();
        a.set_reduced_motion(true);
        a.start_lens_blend(50.0, 1.0);
        assert!(a.active(50.0));
        assert_eq!(a.lens_blend(50.0), 1.0);
        a.frame_drawn(50.0);
        assert!(!a.active(50.0));
    }

    #[test]
    fn enabling_reduced_motion_finishes_active_switches_without_resuming_them() {
        let mut a = Animations::new();
        a.start_lens_blend(50.0, 1.0);
        a.start_flat(50.0, 1.0);
        assert!(a.lens_blend(150.0) < 1.0);
        assert!(a.flat(150.0) < 1.0);
        a.set_reduced_motion(true);
        assert!(a.active(150.0));
        assert_eq!(a.lens_blend(150.0), 1.0);
        assert_eq!(a.flat(150.0), 1.0);
        a.frame_drawn(150.0);
        a.set_reduced_motion(false);
        assert!(!a.active(150.0));
        a.start_flat(160.0, 0.0);
        assert_eq!(a.flat(160.0), 1.0);
    }

    #[test]
    fn timed_animations_and_deadlines() {
        let mut a = Animations::new();
        a.register(AnimId(1), 900.0);
        a.register(AnimId(2), 300.0);
        assert_eq!(a.next_deadline(), Some(300.0));
        a.register(AnimId(2), 1200.0);
        assert_eq!(a.next_deadline(), Some(900.0));
        a.frame_drawn(900.0);
        assert!(a.active(900.0));
        assert_eq!(a.next_deadline(), Some(1200.0));
        a.cancel(AnimId(2));
        assert!(!a.active(901.0));
    }

    #[test]
    fn continuous_animations_have_no_deadline() {
        let mut a = Animations::new();
        a.begin_continuous();
        a.begin_continuous();
        a.frame_drawn(1e9);
        assert!(a.active(1e9));
        assert_eq!(a.next_deadline(), None);
        a.end_continuous();
        assert!(a.active(1e9));
        a.end_continuous();
        a.end_continuous();
        assert!(!a.active(1e9));
    }

    #[test]
    fn ease_endpoints() {
        assert_eq!(ease_in_out(0.0), 0.0);
        assert_eq!(ease_in_out(1.0), 1.0);
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(ease_in_out(-1.0), 0.0);
        assert_eq!(ease_in_out(2.0), 1.0);
    }

    #[test]
    fn monotonic_clock_moves_forward() {
        let c = MonotonicClock::new();
        let a = c.now_ms();
        let b = c.now_ms();
        assert!(a >= 0.0 && b >= a);
    }

    #[test]
    fn flat_tweens_over_300_ms_and_settles() {
        let mut a = Animations::new();
        assert_eq!(a.flat(0.0), 0.0);
        a.start_flat(100.0, 1.0);
        assert!(a.active(100.0));
        assert_eq!(a.next_deadline(), Some(100.0 + FLAT_TWEEN_MS));
        assert!((a.flat(250.0) - 0.5).abs() < 1e-6);
        assert_eq!(a.flat_target(), 1.0);
        a.frame_drawn(399.0);
        assert!(a.active(399.0));
        a.frame_drawn(400.0);
        assert!(!a.active(400.0));
        assert_eq!(a.flat(1e6), 1.0);
        // Back half-way: half the time.
        a.start_flat(1000.0, 0.0);
        a.start_flat(1150.0, 1.0);
        assert!((a.flat(1150.0) - 0.5).abs() < 1e-6);
        assert_eq!(a.next_deadline(), Some(1150.0 + FLAT_TWEEN_MS * 0.5));
        a.set_reduced_motion(true);
        a.start_flat(2000.0, 0.0);
        assert_eq!(a.flat(2000.0), 0.0);
        assert_eq!(a.next_deadline(), Some(2000.0));
    }
}
