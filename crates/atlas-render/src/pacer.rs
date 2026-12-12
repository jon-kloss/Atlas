//! Frame pacing: the frame-rate cap of SDD 17.5 (30, 60 or display rate) and
//! the 30 frames per second of low-power mode (17.3).
//!
//! With [`FrameCap::Display`] the swap chain's vsync paces the frames and the
//! pacer lets every one through. With a fixed cap on a faster display, frames
//! are skipped by time: each frame is due one interval after the last one was
//! due, so the long-run rate is the cap whatever the display rate. No GPU
//! types here; all times are monotonic milliseconds.

/// The frame-rate cap the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameCap {
    Hz30,
    Hz60,
    /// The display's own rate, paced by vsync.
    #[default]
    Display,
}

impl FrameCap {
    /// The interval between frames, ms; `None` for the display rate.
    #[must_use]
    pub fn interval_ms(self) -> Option<f64> {
        match self {
            Self::Hz30 => Some(1000.0 / 30.0),
            Self::Hz60 => Some(1000.0 / 60.0),
            Self::Display => None,
        }
    }

    /// Parses `30`, `60` or `display`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "30" => Some(Self::Hz30),
            "60" => Some(Self::Hz60),
            "display" => Some(Self::Display),
            _ => None,
        }
    }
}

/// Lets frames through at the cap.
#[derive(Debug, Clone, Default)]
pub struct FramePacer {
    cap: FrameCap,
    /// When the next frame is due, ms. `None` before the first frame.
    due_ms: Option<f64>,
}

impl FramePacer {
    #[must_use]
    pub fn new(cap: FrameCap) -> Self {
        Self { cap, due_ms: None }
    }

    #[must_use]
    pub fn cap(&self) -> FrameCap {
        self.cap
    }

    /// Changes the cap; the next frame may be drawn at once.
    pub fn set_cap(&mut self, cap: FrameCap) {
        self.cap = cap;
        self.due_ms = None;
    }

    /// A frame may start at `now_ms`. A quarter interval early is accepted,
    /// so vsync jitter does not push a frame a whole display refresh late.
    #[must_use]
    pub fn ready(&self, now_ms: f64) -> bool {
        match (self.cap.interval_ms(), self.due_ms) {
            (Some(interval), Some(due)) => now_ms >= due - interval * 0.25,
            _ => true,
        }
    }

    /// A frame started at `now_ms`: the next is due one interval after this
    /// one was due, or one interval from now when this one started later
    /// than the early tolerance after its due time (an idle spell, a stall,
    /// a late wake-up): no burst to catch up.
    pub fn mark_drawn(&mut self, now_ms: f64) {
        let Some(interval) = self.cap.interval_ms() else {
            return;
        };
        let next = match self.due_ms {
            Some(due) if now_ms - due <= interval * 0.25 => due + interval,
            _ => now_ms + interval,
        };
        self.due_ms = Some(next);
    }

    /// Whether to draw a frame at `now_ms`; if so it is counted as drawn.
    pub fn should_draw(&mut self, now_ms: f64) -> bool {
        let ready = self.ready(now_ms);
        if ready {
            self.mark_drawn(now_ms);
        }
        ready
    }

    /// When a timer-driven loop should next wake to draw, ms: the time the
    /// next frame is accepted, or `now`-or-earlier (any time) when the cap is
    /// the display rate or nothing was drawn yet.
    #[must_use]
    pub fn next_wake(&self) -> f64 {
        match (self.cap.interval_ms(), self.due_ms) {
            (Some(interval), Some(due)) => due - interval * 0.25,
            _ => f64::NEG_INFINITY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames let through in `secs` seconds of a display refreshing at `hz`,
    /// with a little jitter on each refresh.
    fn frames_over(cap: FrameCap, hz: f64, secs: f64) -> u32 {
        let mut pacer = FramePacer::new(cap);
        let period = 1000.0 / hz;
        let mut drawn = 0;
        let mut i = 0u32;
        loop {
            // +/- 0.3 ms of deterministic jitter.
            let jitter = (f64::from(i % 7) - 3.0) * 0.1;
            let t = f64::from(i) * period + jitter;
            if t >= secs * 1000.0 {
                break;
            }
            if pacer.should_draw(t) {
                drawn += 1;
            }
            i += 1;
        }
        drawn
    }

    #[test]
    fn cap_30_on_faster_displays() {
        for hz in [60.0, 120.0, 144.0] {
            for secs in [1.0, 10.0] {
                let n = f64::from(frames_over(FrameCap::Hz30, hz, secs));
                let want = 30.0 * secs;
                assert!((n - want).abs() <= secs, "{hz} Hz over {secs} s: {n}");
            }
            let one = frames_over(FrameCap::Hz30, hz, 1.0);
            assert!((29..=31).contains(&one), "{hz} Hz: {one}");
        }
    }

    #[test]
    fn cap_60_on_faster_displays() {
        for hz in [60.0, 120.0, 144.0, 240.0] {
            let n = frames_over(FrameCap::Hz60, hz, 1.0);
            assert!((59..=61).contains(&n), "{hz} Hz: {n}");
        }
    }

    #[test]
    fn display_cap_lets_every_frame_through() {
        assert_eq!(frames_over(FrameCap::Display, 144.0, 1.0), 144);
        assert_eq!(
            FramePacer::new(FrameCap::Display).next_wake(),
            f64::NEG_INFINITY
        );
    }

    #[test]
    fn slower_display_is_not_held_back() {
        // A 30 Hz cap on a 30 Hz display draws every refresh.
        let n = frames_over(FrameCap::Hz30, 30.0, 2.0);
        assert!((59..=61).contains(&n), "{n}");
    }

    #[test]
    fn first_frame_after_idle_is_immediate_and_no_burst_follows() {
        let mut p = FramePacer::new(FrameCap::Hz30);
        assert!(p.should_draw(0.0));
        assert!(!p.should_draw(10.0));
        assert!(p.ready(30.0));
        // Idle for five seconds, then a frame at once ...
        assert!(p.should_draw(5000.0));
        // ... and the next one a full interval later, not a catch-up burst.
        assert!(!p.should_draw(5010.0));
        assert!(!p.ready(5020.0));
        assert!(p.should_draw(5034.0));
        assert!((p.next_wake() - (5000.0 + 2000.0 / 30.0 - 25.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn late_frame_does_not_pull_the_next_one_early() {
        let mut p = FramePacer::new(FrameCap::Hz30);
        assert!(p.should_draw(66.7));
        // Due at 100, drawn 30 ms late: the next waits a full interval.
        assert!(p.should_draw(130.0));
        assert!(!p.should_draw(137.0));
        assert!(!p.ready(150.0));
        assert!(p.ready(160.0));
    }

    #[test]
    fn set_cap_resets() {
        let mut p = FramePacer::new(FrameCap::Hz30);
        assert!(p.should_draw(0.0));
        p.set_cap(FrameCap::Hz60);
        assert!(p.ready(1.0));
        assert_eq!(p.cap(), FrameCap::Hz60);
    }

    #[test]
    fn parse_caps() {
        assert_eq!(FrameCap::parse("30"), Some(FrameCap::Hz30));
        assert_eq!(FrameCap::parse("60"), Some(FrameCap::Hz60));
        assert_eq!(FrameCap::parse("display"), Some(FrameCap::Display));
        assert_eq!(FrameCap::parse("90"), None);
    }
}
