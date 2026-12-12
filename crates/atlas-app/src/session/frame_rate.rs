//! The frame-rate item of the status area (#136). Pure: the shell calls
//! [`FrameMeter::frame`] once per drawn frame with the clock in
//! milliseconds; the meter answers with a value at most once a second, and
//! never when it is off (no `--show-frame-rate`).

/// Counts frames and reports the rate over each full second.
#[derive(Clone, Debug)]
pub struct FrameMeter {
    enabled: bool,
    window_start: Option<f64>,
    frames: u32,
}

/// The interval between reports, in milliseconds.
pub const REPORT_MS: f64 = 1000.0;

impl FrameMeter {
    /// A meter that reports only when `enabled`.
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            window_start: None,
            frames: 0,
        }
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// One frame was drawn at `now_ms`. Returns the frames per second over
    /// the window that just ended, once a second.
    pub fn frame(&mut self, now_ms: f64) -> Option<f32> {
        if !self.enabled {
            return None;
        }
        let start = *self.window_start.get_or_insert(now_ms);
        self.frames += 1;
        let elapsed = now_ms - start;
        if elapsed < REPORT_MS {
            return None;
        }
        // The frames since `start` span `elapsed`; the first frame opened
        // the window, so it is not counted in the rate.
        let fps = (self.frames - 1) as f64 / (elapsed / 1000.0);
        self.window_start = Some(now_ms);
        self.frames = 1;
        Some(fps as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_never_reports() {
        let mut m = FrameMeter::new(false);
        assert!((0..500).all(|i| m.frame(f64::from(i) * 16.0).is_none()));
    }

    #[test]
    fn reports_once_a_second() {
        let mut m = FrameMeter::new(true);
        let mut got = Vec::new();
        // 60 frames a second for 3.5 seconds.
        for i in 0..210 {
            if let Some(f) = m.frame(f64::from(i) * 1000.0 / 60.0) {
                got.push(f);
            }
        }
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|f| (f - 60.0).abs() < 1.5), "{got:?}");
    }

    #[test]
    fn a_slow_start_is_not_averaged_in_twice() {
        let mut m = FrameMeter::new(true);
        assert!(m.frame(0.0).is_none());
        let f = m.frame(2000.0).unwrap();
        assert!((f - 0.5).abs() < 1e-3);
    }
}
