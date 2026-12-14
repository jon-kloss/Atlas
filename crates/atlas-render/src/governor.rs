//! The quality governor (#114, SDD 19): watches frame times and steps bloom
//! and anti-aliasing down when the frame rate stays below 45 frames per
//! second for two seconds, and back up when it has been well above for a
//! long while. Pure: no GPU, no clock of its own; the caller feeds it the
//! CPU interval of each frame drawn while the loop draws continuously.
//!
//! The frame rate at a moment is taken over the last [`MOMENT_FRAMES`]
//! frames (frames over their elapsed time), so the alternation of 16.7 and
//! 33.3 ms frames a 60 Hz display shows when frames are missed reads as the
//! 40 frames per second it is, and a single long frame (a resize, shader
//! compilation) reads as a short dip. A rung is stepped down when that rate
//! has been below [`STEP_DOWN_BELOW_FPS`] continuously for
//! [`STEP_DOWN_AFTER_MS`]. A run's length counts each frame as at most
//! [`STALL_CAP_MS`], so one stall of seconds (a sleeping laptop, a debugger)
//! is not two seconds of slow drawing by itself.
//!
//! Stepping back up is not in the SDD. Assumed (issue #114): one rung after
//! [`STEP_UP_AFTER_MS`] of drawing above [`STEP_UP_ABOVE_FPS`] (idle spells
//! pause the count, a slower frame window resets it), never
//! within [`NO_STEP_UP_WITHIN_MS`] of the last step down, so the ladder does
//! not oscillate. Also assumed: at the bottom rung, a rate still below
//! [`LOW_POWER_BELOW_FPS`] for two seconds proposes low-power mode (#116),
//! once.
//!
//! Ribbons give way before buildings (#437, QUESTIONS 54): while ribbons are
//! drawn ([`Governor::set_ribbons_shown`]) a step down first takes the
//! [`RibbonDetail`] down, pulses first (they stand still as arrows), then
//! thinner and fewer ribbons, and
//! only then bloom and anti-aliasing. Stepping up gives the quality rungs
//! back first and the ribbon detail last. With no ribbons drawn the ribbon
//! steps are skipped, so they never delay a step that changes the picture.

use std::collections::VecDeque;

use crate::renderer::{AntiAliasing, Bloom, RenderQuality};

/// Frames the momentary frame rate is measured over.
pub const MOMENT_FRAMES: usize = 4;
/// The most one frame adds to a run's length, ms.
pub const STALL_CAP_MS: f64 = 250.0;
/// Frames ignored after start, a resize or a quality change: the first
/// frames pay for pipeline and target creation.
pub const GRACE_FRAMES: u32 = 30;
/// Below this rate for [`STEP_DOWN_AFTER_MS`], step down one rung (SDD 19).
pub const STEP_DOWN_BELOW_FPS: f64 = 45.0;
/// How long the rate must stay below [`STEP_DOWN_BELOW_FPS`], ms (SDD 19).
pub const STEP_DOWN_AFTER_MS: f64 = 2000.0;
/// Above this rate for [`STEP_UP_AFTER_MS`], step up one rung.
pub const STEP_UP_ABOVE_FPS: f64 = 55.0;
/// How long the rate must stay above [`STEP_UP_ABOVE_FPS`], ms.
pub const STEP_UP_AFTER_MS: f64 = 10_000.0;
/// No step up within this long of the last step down, ms.
pub const NO_STEP_UP_WITHIN_MS: f64 = 30_000.0;
/// At the bottom rung, below this rate for [`STEP_DOWN_AFTER_MS`], propose
/// low-power mode (SDD 19 "never below 30").
pub const LOW_POWER_BELOW_FPS: f64 = 30.0;

/// The rungs of the quality ladder, best first: each step down gives up
/// one thing. Ordered, so `Full > NoAa`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QualityLevel {
    /// No bloom, no anti-aliasing. The bottom; low-power mode (#116) uses it.
    NoAa,
    /// 4x MSAA, no bloom.
    NoBloom,
    /// 4x MSAA, bloom at quarter resolution with 3 levels.
    BloomHalf,
    /// 4x MSAA, full bloom.
    #[default]
    Full,
}

impl QualityLevel {
    /// Every rung, best first.
    pub const LADDER: [Self; 4] = [Self::Full, Self::BloomHalf, Self::NoBloom, Self::NoAa];

    /// A short stable name, for reports, logs and the status area.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::BloomHalf => "bloom-half",
            Self::NoBloom => "no-bloom",
            Self::NoAa => "no-aa",
        }
    }

    /// The rung below, `None` at the bottom.
    #[must_use]
    pub const fn down(self) -> Option<Self> {
        match self {
            Self::Full => Some(Self::BloomHalf),
            Self::BloomHalf => Some(Self::NoBloom),
            Self::NoBloom => Some(Self::NoAa),
            Self::NoAa => None,
        }
    }

    /// The rung above, `None` at the top.
    #[must_use]
    pub const fn up(self) -> Option<Self> {
        match self {
            Self::NoAa => Some(Self::NoBloom),
            Self::NoBloom => Some(Self::BloomHalf),
            Self::BloomHalf => Some(Self::Full),
            Self::Full => None,
        }
    }

    /// `quality` with this rung as a ceiling: never adds what `quality`
    /// does not have, so the user's settings cap the ladder. HDR is kept on
    /// every rung.
    #[must_use]
    pub fn limit(self, quality: RenderQuality) -> RenderQuality {
        let (bloom, aa) = match self {
            Self::Full => (Bloom::Full, AntiAliasing::Msaa4),
            Self::BloomHalf => (Bloom::Half, AntiAliasing::Msaa4),
            Self::NoBloom => (Bloom::Off, AntiAliasing::Msaa4),
            Self::NoAa => (Bloom::Off, AntiAliasing::Off),
        };
        RenderQuality {
            aa: quality.aa.min(aa),
            hdr: quality.hdr,
            bloom: quality.bloom.min(bloom),
        }
    }

    /// The rungs the governor moves between for `effective`, the function
    /// from a rung to the quality drawn: `(ceiling, floor)`. The ceiling is
    /// the lowest rung drawn like the top (so with bloom unavailable or off
    /// the ladder starts at `NoBloom`); the floor is the highest rung drawn
    /// like the bottom, never above the ceiling.
    #[must_use]
    pub fn range(effective: impl Fn(Self) -> RenderQuality) -> (Self, Self) {
        let top = effective(Self::Full);
        let bottom = effective(Self::NoAa);
        let ceiling = Self::LADDER
            .into_iter()
            .rev()
            .find(|&l| effective(l) == top)
            .unwrap_or(Self::Full);
        let floor = Self::LADDER
            .into_iter()
            .find(|&l| effective(l) == bottom)
            .unwrap_or(Self::NoAa);
        (ceiling, floor.min(ceiling))
    }
}

/// How much of the ribbon pass is drawn (#437): what ribbons give up,
/// before buildings do, when frames are slow. Ordered, so `Full > Thin`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RibbonDetail {
    /// Thinner, and only the strongest half of the ribbons.
    Thin,
    /// Direction pulses stand still: static arrows, as with reduced
    /// motion, so the map no longer draws every frame for them.
    Calm,
    /// Everything.
    #[default]
    Full,
}

impl RibbonDetail {
    /// A short stable name, for reports and logs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Full => "ribbons-full",
            Self::Calm => "ribbons-calm",
            Self::Thin => "ribbons-thin",
        }
    }

    /// The step below, `None` at the bottom.
    #[must_use]
    pub const fn down(self) -> Option<Self> {
        match self {
            Self::Full => Some(Self::Calm),
            Self::Calm => Some(Self::Thin),
            Self::Thin => None,
        }
    }

    /// The step above, `None` at the top.
    #[must_use]
    pub const fn up(self) -> Option<Self> {
        match self {
            Self::Thin => Some(Self::Calm),
            Self::Calm => Some(Self::Full),
            Self::Full => None,
        }
    }

    /// Whether pulses may move. Below `Full` they are static arrows; with
    /// reduced motion they are arrows at every detail.
    #[must_use]
    pub const fn pulses(self) -> bool {
        matches!(self, Self::Full)
    }

    /// Width factor of every ribbon.
    #[must_use]
    pub const fn width(self) -> f32 {
        match self {
            Self::Thin => 0.6,
            _ => 1.0,
        }
    }

    /// The most ribbons drawn of `n`.
    #[must_use]
    pub const fn keep(self, n: u32) -> u32 {
        match self {
            Self::Thin => n.div_ceil(2),
            _ => n,
        }
    }
}

/// What the governor decided on a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GovernorEvent {
    /// Draw at this lower rung from the next frame.
    StepDown(QualityLevel),
    /// Draw at this higher rung from the next frame.
    StepUp(QualityLevel),
    /// Draw ribbons at this detail from the next frame (#437): a step down
    /// or up that ribbons take before (down) or after (up) the rungs.
    Ribbons(RibbonDetail),
    /// At the bottom rung the rate stayed below 30: propose low-power mode
    /// (#116). Sent once until the governor steps up or is reset.
    ProposeLowPower,
}

/// Steps the quality ladder from frame times. See the module docs.
#[derive(Clone, Debug)]
pub struct Governor {
    level: QualityLevel,
    ceiling: QualityLevel,
    floor: QualityLevel,
    /// Intervals of the last [`MOMENT_FRAMES`] frames, ms.
    recent: VecDeque<f64>,
    /// Frames still to ignore.
    grace: u32,
    /// Clock time the current run below 45 began, ms.
    below_since: Option<f64>,
    /// Drawing time of the current run above 55, ms; idle spells pause it.
    above_ms: f64,
    /// Clock time the current run below 30 began, ms.
    crawl_since: Option<f64>,
    last_down_ms: Option<f64>,
    low_power_proposed: bool,
    /// Ribbon detail in force (#437).
    ribbons: RibbonDetail,
    /// Whether ribbons are drawn, so their steps change the picture.
    ribbons_shown: bool,
    /// Whether pulses would move at full detail.
    pulses_wanted: bool,
}

impl Default for Governor {
    fn default() -> Self {
        Self::new(QualityLevel::Full, QualityLevel::NoAa)
    }
}

impl Governor {
    /// A governor starting at `ceiling`, moving between it and `floor`.
    #[must_use]
    pub fn new(ceiling: QualityLevel, floor: QualityLevel) -> Self {
        let floor = floor.min(ceiling);
        Self {
            level: ceiling,
            ceiling,
            floor,
            recent: VecDeque::with_capacity(MOMENT_FRAMES),
            grace: GRACE_FRAMES,
            below_since: None,
            above_ms: 0.0,
            crawl_since: None,
            last_down_ms: None,
            low_power_proposed: false,
            ribbons: RibbonDetail::Full,
            ribbons_shown: false,
            pulses_wanted: false,
        }
    }

    /// The ribbon detail in force (#437).
    #[must_use]
    pub fn ribbon_detail(&self) -> RibbonDetail {
        self.ribbons
    }

    /// Whether ribbons are drawn: only then do steps take their detail
    /// down or up. The detail reached is kept while none are drawn.
    pub fn set_ribbons_shown(&mut self, shown: bool) {
        self.ribbons_shown = shown;
    }

    /// Whether pulses would move at full detail (asked for, motion not
    /// reduced). When they would not, `Calm` draws what `Full` draws, so
    /// steps skip it and go between `Full` and `Thin` directly.
    pub fn set_pulses_wanted(&mut self, wanted: bool) {
        self.pulses_wanted = wanted;
    }

    /// Puts the ribbon detail back to full: a new ribbon set or a new
    /// focus starts with everything, so pulses stopped by an earlier slow
    /// spell do not stay stopped for good (the loop goes idle once they
    /// stand still, and an idle loop never earns a step up).
    pub fn reset_ribbons(&mut self) {
        self.ribbons = RibbonDetail::Full;
    }

    /// The ribbon step below the detail in force that changes the picture.
    fn ribbon_down(&self) -> Option<RibbonDetail> {
        match self.ribbons.down()? {
            RibbonDetail::Calm if !self.pulses_wanted => Some(RibbonDetail::Thin),
            d => Some(d),
        }
    }

    /// The ribbon step above that changes the picture.
    fn ribbon_up(&self) -> Option<RibbonDetail> {
        match self.ribbons.up()? {
            RibbonDetail::Calm if !self.pulses_wanted => Some(RibbonDetail::Full),
            d => Some(d),
        }
    }

    /// The rung in force.
    #[must_use]
    pub fn level(&self) -> QualityLevel {
        self.level
    }

    /// The highest and lowest rungs the governor may use.
    #[must_use]
    pub fn range(&self) -> (QualityLevel, QualityLevel) {
        (self.ceiling, self.floor)
    }

    /// Changes the rungs the governor may use (a setting or the theme
    /// changed what can be drawn). A level at the old ceiling moves to the
    /// new one; any other is kept within the range. Returns the level. A
    /// changed level starts a grace period.
    pub fn set_range(&mut self, ceiling: QualityLevel, floor: QualityLevel) -> QualityLevel {
        let at_top = self.level == self.ceiling;
        self.ceiling = ceiling;
        self.floor = floor.min(ceiling);
        let level = if at_top {
            self.ceiling
        } else {
            self.level.clamp(self.floor, self.ceiling)
        };
        if level != self.level {
            self.level = level;
            self.restart();
        }
        self.level
    }

    /// Starts again at the top of the range with no history, as at start.
    pub fn reset(&mut self) {
        let (shown, wanted) = (self.ribbons_shown, self.pulses_wanted);
        *self = Self::new(self.ceiling, self.floor);
        self.ribbons_shown = shown;
        self.pulses_wanted = wanted;
    }

    /// The target was resized or the quality changed from outside: ignore
    /// the next [`GRACE_FRAMES`] frames and forget the runs.
    pub fn restart(&mut self) {
        self.grace = GRACE_FRAMES;
        self.above_ms = 0.0;
        self.idle();
    }

    /// The loop stopped drawing (nothing to draw, SDD 18.5 "Idle"): idle
    /// time does not count, so the slow runs and the momentary window
    /// start afresh with the next frame, and the fast run pauses.
    pub fn idle(&mut self) {
        self.recent.clear();
        self.below_since = None;
        self.crawl_since = None;
    }

    /// One frame drawn at clock time `now_ms`, `frame_ms` after the
    /// previous one while drawing continuously. Returns the decision, if
    /// any; on a step the caller draws at [`Governor::level`] from the next
    /// frame. Non-finite or non-positive intervals are ignored.
    pub fn on_frame(&mut self, now_ms: f64, frame_ms: f64) -> Option<GovernorEvent> {
        if !(frame_ms.is_finite() && frame_ms > 0.0 && now_ms.is_finite()) {
            return None;
        }
        if self.grace > 0 {
            self.grace -= 1;
            return None;
        }
        if self.recent.len() == MOMENT_FRAMES {
            self.recent.pop_front();
        }
        self.recent.push_back(frame_ms);
        if self.recent.len() < MOMENT_FRAMES {
            return None;
        }
        let elapsed: f64 = self.recent.iter().sum();
        let fps = MOMENT_FRAMES as f64 * 1000.0 / elapsed;
        // A run starts where the window that first showed it starts, each
        // frame in it counted as at most a stall's worth.
        let capped: f64 = self.recent.iter().map(|&f| f.min(STALL_CAP_MS)).sum();
        let window_start = now_ms - capped;

        if fps < STEP_DOWN_BELOW_FPS {
            self.above_ms = 0.0;
            let since = *self.below_since.get_or_insert(window_start);
            if fps < LOW_POWER_BELOW_FPS {
                self.crawl_since.get_or_insert(window_start);
            } else {
                self.crawl_since = None;
            }
            if now_ms - since >= STEP_DOWN_AFTER_MS {
                if self.ribbons_shown
                    && let Some(down) = self.ribbon_down()
                {
                    self.ribbons = down;
                    self.last_down_ms = Some(now_ms);
                    self.restart();
                    return Some(GovernorEvent::Ribbons(down));
                }
                if self.level > self.floor
                    && let Some(down) = self.level.down()
                {
                    self.level = down.max(self.floor);
                    self.last_down_ms = Some(now_ms);
                    self.restart();
                    return Some(GovernorEvent::StepDown(self.level));
                }
                if let Some(crawl) = self.crawl_since
                    && now_ms - crawl >= STEP_DOWN_AFTER_MS
                    && !self.low_power_proposed
                {
                    self.low_power_proposed = true;
                    return Some(GovernorEvent::ProposeLowPower);
                }
            }
            return None;
        }
        self.below_since = None;
        self.crawl_since = None;
        if fps <= STEP_UP_ABOVE_FPS {
            self.above_ms = 0.0;
            return None;
        }
        self.above_ms += frame_ms.min(STALL_CAP_MS);
        let settled = self
            .last_down_ms
            .is_none_or(|t| now_ms - t >= NO_STEP_UP_WITHIN_MS);
        if self.level < self.ceiling
            && self.above_ms >= STEP_UP_AFTER_MS
            && settled
            && let Some(up) = self.level.up()
        {
            self.level = up.min(self.ceiling);
            self.low_power_proposed = false;
            self.restart();
            return Some(GovernorEvent::StepUp(self.level));
        }
        if self.level == self.ceiling
            && self.ribbons_shown
            && self.above_ms >= STEP_UP_AFTER_MS
            && settled
            && let Some(up) = self.ribbon_up()
        {
            self.ribbons = up;
            self.low_power_proposed = false;
            self.restart();
            return Some(GovernorEvent::Ribbons(up));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds frames at `fps` for `secs`, from clock time `*now`; returns
    /// the events.
    fn run(g: &mut Governor, now: &mut f64, fps: f64, secs: f64) -> Vec<GovernorEvent> {
        let dt = 1000.0 / fps;
        let n = (secs * fps).round() as usize;
        let mut out = Vec::new();
        for _ in 0..n {
            *now += dt;
            out.extend(g.on_frame(*now, dt));
        }
        out
    }

    fn settled() -> (Governor, f64) {
        let mut g = Governor::default();
        let mut now = 0.0;
        assert!(run(&mut g, &mut now, 60.0, 2.0).is_empty());
        (g, now)
    }

    #[test]
    fn two_seconds_at_40_steps_down_once() {
        let (mut g, mut now) = settled();
        let ev = run(&mut g, &mut now, 40.0, 2.0);
        assert_eq!(ev, vec![GovernorEvent::StepDown(QualityLevel::BloomHalf)]);
        assert_eq!(g.level(), QualityLevel::BloomHalf);
        // Back to 60 at once: nothing more.
        assert!(run(&mut g, &mut now, 60.0, 5.0).is_empty());
    }

    #[test]
    fn one_point_nine_seconds_at_40_does_not() {
        let (mut g, mut now) = settled();
        assert!(run(&mut g, &mut now, 40.0, 1.9).is_empty());
        assert!(run(&mut g, &mut now, 60.0, 3.0).is_empty());
        assert_eq!(g.level(), QualityLevel::Full);
    }

    #[test]
    fn a_single_hitch_does_not() {
        let (mut g, mut now) = settled();
        now += 200.0;
        assert_eq!(g.on_frame(now, 200.0), None);
        assert!(run(&mut g, &mut now, 60.0, 5.0).is_empty());
        // Nor one hitch a second.
        for _ in 0..10 {
            now += 200.0;
            assert_eq!(g.on_frame(now, 200.0), None);
            assert!(run(&mut g, &mut now, 60.0, 0.8).is_empty());
        }
        assert_eq!(g.level(), QualityLevel::Full);
    }

    #[test]
    fn missed_vsync_frames_count_as_the_rate_they_give() {
        // 60 Hz display, every other frame missed: 16.7, 33.3, ... = 40.
        let (mut g, mut now) = settled();
        let mut events = Vec::new();
        for i in 0..100 {
            let dt = if i % 2 == 0 {
                1000.0 / 60.0
            } else {
                2000.0 / 60.0
            };
            now += dt;
            events.extend(g.on_frame(now, dt));
        }
        assert_eq!(
            events,
            vec![GovernorEvent::StepDown(QualityLevel::BloomHalf)]
        );
        // One miss in four is 48 frames per second: no step.
        let (mut g, mut now) = settled();
        for i in 0..400 {
            let dt = if i % 4 == 0 {
                2000.0 / 60.0
            } else {
                1000.0 / 60.0
            };
            now += dt;
            assert_eq!(g.on_frame(now, dt), None);
        }
    }

    #[test]
    fn grace_frames_after_start_and_restart_are_ignored() {
        let mut g = Governor::default();
        let mut now = 0.0;
        // 29 very slow frames at start: ignored whatever they last.
        for _ in 0..GRACE_FRAMES {
            now += 500.0;
            assert_eq!(g.on_frame(now, 500.0), None);
        }
        assert!(run(&mut g, &mut now, 60.0, 1.0).is_empty());
        g.restart();
        for _ in 0..GRACE_FRAMES {
            now += 500.0;
            assert_eq!(g.on_frame(now, 500.0), None);
        }
        assert_eq!(g.level(), QualityLevel::Full);
    }

    #[test]
    fn steps_down_the_whole_ladder_and_proposes_low_power_once() {
        let (mut g, mut now) = settled();
        let ev = run(&mut g, &mut now, 20.0, 20.0);
        assert_eq!(
            ev,
            vec![
                GovernorEvent::StepDown(QualityLevel::BloomHalf),
                GovernorEvent::StepDown(QualityLevel::NoBloom),
                GovernorEvent::StepDown(QualityLevel::NoAa),
                GovernorEvent::ProposeLowPower,
            ]
        );
        // At 40 at the bottom: no proposal (not below 30).
        let mut g = Governor::new(QualityLevel::NoAa, QualityLevel::NoAa);
        let mut now = 0.0;
        assert!(run(&mut g, &mut now, 40.0, 10.0).is_empty());
    }

    #[test]
    fn each_step_waits_for_grace_and_two_new_seconds() {
        let (mut g, mut now) = settled();
        let start = now;
        let mut at = Vec::new();
        let dt = 25.0;
        for _ in 0..400 {
            now += dt;
            if g.on_frame(now, dt).is_some() {
                at.push(now - start);
            }
        }
        assert_eq!(at.len(), 3);
        assert!(at[0] <= 2000.0 + 1e-6, "{at:?}");
        for w in at.windows(2) {
            // 30 grace frames, then 2 s from the end of the grace.
            assert!(w[1] - w[0] >= 2000.0 + 30.0 * dt - 1e-6, "{at:?}");
        }
    }

    #[test]
    fn recovery_after_ten_seconds_above_55_and_not_within_30_of_a_step_down() {
        let (mut g, mut now) = settled();
        assert_eq!(
            run(&mut g, &mut now, 40.0, 2.0),
            vec![GovernorEvent::StepDown(QualityLevel::BloomHalf)]
        );
        let down_at = now;
        // 29 s at 60: no step up yet (within 30 s of the step down).
        assert!(run(&mut g, &mut now, 60.0, 29.0).is_empty());
        // Then within a second it steps up.
        let ev = run(&mut g, &mut now, 60.0, 1.5);
        assert_eq!(ev, vec![GovernorEvent::StepUp(QualityLevel::Full)]);
        assert!(now - down_at >= NO_STEP_UP_WITHIN_MS);
        assert!(run(&mut g, &mut now, 60.0, 60.0).is_empty());
    }

    #[test]
    fn recovery_needs_ten_continuous_seconds() {
        // Start low, long after any step down.
        let mut g = Governor::new(QualityLevel::Full, QualityLevel::NoAa);
        let mut now = 0.0;
        run(&mut g, &mut now, 20.0, 12.0);
        assert_eq!(g.level(), QualityLevel::NoAa);
        run(&mut g, &mut now, 50.0, 31.0);
        assert_eq!(g.level(), QualityLevel::NoAa);
        // Grace frames, then 9 s above 55, then a dip to 50: no step.
        run(&mut g, &mut now, 60.0, 0.5);
        assert!(run(&mut g, &mut now, 60.0, 9.0).is_empty());
        assert!(run(&mut g, &mut now, 50.0, 1.0).is_empty());
        assert!(run(&mut g, &mut now, 60.0, 9.0).is_empty());
        let ev = run(&mut g, &mut now, 60.0, 1.5);
        assert_eq!(ev, vec![GovernorEvent::StepUp(QualityLevel::NoBloom)]);
    }

    #[test]
    fn idle_time_does_not_count() {
        let (mut g, mut now) = settled();
        // 1.5 s slow, idle for a minute, 1.5 s slow: never 2 s in a row.
        assert!(run(&mut g, &mut now, 40.0, 1.5).is_empty());
        g.idle();
        now += 60_000.0;
        assert!(run(&mut g, &mut now, 40.0, 1.5).is_empty());
        assert_eq!(g.level(), QualityLevel::Full);
        // Idle does not count towards stepping up either, but it only
        // pauses the fast run: 10 s of drawing in bursts steps up.
        let mut g = Governor::new(QualityLevel::Full, QualityLevel::NoAa);
        let mut now = 0.0;
        // 30 grace frames (1.5 s at 20), then 2 s below 45.
        run(&mut g, &mut now, 20.0, 4.0);
        assert_eq!(g.level(), QualityLevel::BloomHalf);
        now += 60_000.0;
        run(&mut g, &mut now, 60.0, 0.5);
        assert!(run(&mut g, &mut now, 60.0, 4.0).is_empty());
        g.idle();
        now += 120_000.0;
        assert!(run(&mut g, &mut now, 60.0, 4.0).is_empty());
        g.idle();
        now += 120_000.0;
        let ev = run(&mut g, &mut now, 60.0, 3.0);
        assert_eq!(ev, vec![GovernorEvent::StepUp(QualityLevel::Full)]);
    }

    #[test]
    fn one_long_stall_does_not_step_down() {
        let (mut g, mut now) = settled();
        for stall in [2100.0, 5000.0, 60_000.0] {
            now += stall;
            assert_eq!(g.on_frame(now, stall), None);
            assert!(run(&mut g, &mut now, 60.0, 3.0).is_empty());
        }
        assert_eq!(g.level(), QualityLevel::Full);
        // Very slow frames still step down, after 2 s of them.
        let ev = run(&mut g, &mut now, 2.0, 3.0);
        assert_eq!(ev, vec![GovernorEvent::StepDown(QualityLevel::BloomHalf)]);
    }

    #[test]
    fn the_range_caps_the_ladder() {
        // Bloom unavailable: the ladder starts at NoBloom and never turns
        // bloom on.
        let mut g = Governor::new(QualityLevel::NoBloom, QualityLevel::NoAa);
        assert_eq!(g.level(), QualityLevel::NoBloom);
        let mut now = 0.0;
        run(&mut g, &mut now, 20.0, 4.0);
        assert_eq!(g.level(), QualityLevel::NoAa);
        run(&mut g, &mut now, 60.0, 60.0);
        assert_eq!(g.level(), QualityLevel::NoBloom);
        run(&mut g, &mut now, 60.0, 60.0);
        assert_eq!(g.level(), QualityLevel::NoBloom);
        // A floor above NoAa (no MSAA on this adapter).
        let mut g = Governor::new(QualityLevel::Full, QualityLevel::NoBloom);
        let mut now = 0.0;
        let ev = run(&mut g, &mut now, 20.0, 20.0);
        assert_eq!(ev.last(), Some(&GovernorEvent::ProposeLowPower));
        assert_eq!(g.level(), QualityLevel::NoBloom);
        // Narrowing the range moves the level into it; at the top, it
        // follows the ceiling back up.
        let mut g = Governor::default();
        assert_eq!(
            g.set_range(QualityLevel::NoBloom, QualityLevel::NoAa),
            QualityLevel::NoBloom
        );
        assert_eq!(
            g.set_range(QualityLevel::Full, QualityLevel::NoAa),
            QualityLevel::Full
        );
        // Below the top it stays where the governor put it.
        let mut now = 0.0;
        run(&mut g, &mut now, 20.0, 4.0);
        assert_eq!(g.level(), QualityLevel::BloomHalf);
        assert_eq!(
            g.set_range(QualityLevel::Full, QualityLevel::NoBloom),
            QualityLevel::BloomHalf
        );
    }

    #[test]
    fn ribbons_give_way_first_and_come_back_last() {
        let (mut g, mut now) = settled();
        g.set_ribbons_shown(true);
        g.set_pulses_wanted(true);
        let ev = run(&mut g, &mut now, 40.0, 20.0);
        assert_eq!(
            ev[..3],
            [
                GovernorEvent::Ribbons(RibbonDetail::Calm),
                GovernorEvent::Ribbons(RibbonDetail::Thin),
                GovernorEvent::StepDown(QualityLevel::BloomHalf),
            ]
        );
        assert_eq!(g.ribbon_detail(), RibbonDetail::Thin);
        // Back up: the rungs first, the ribbon detail last.
        let ev = run(&mut g, &mut now, 60.0, 200.0);
        let ribbons_at = ev
            .iter()
            .position(|e| matches!(e, GovernorEvent::Ribbons(_)))
            .expect("ribbons step up");
        assert!(
            ev[..ribbons_at]
                .iter()
                .all(|e| matches!(e, GovernorEvent::StepUp(_)))
        );
        assert_eq!(g.level(), QualityLevel::Full);
        assert_eq!(g.ribbon_detail(), RibbonDetail::Full);
        assert_eq!(
            ev[ribbons_at..],
            [
                GovernorEvent::Ribbons(RibbonDetail::Calm),
                GovernorEvent::Ribbons(RibbonDetail::Full),
            ]
        );
    }

    #[test]
    fn without_ribbons_their_steps_are_skipped() {
        let (mut g, mut now) = settled();
        let ev = run(&mut g, &mut now, 40.0, 2.0);
        assert_eq!(ev, vec![GovernorEvent::StepDown(QualityLevel::BloomHalf)]);
        // Down the whole ladder, to low power, and back up: never a ribbon
        // step while no ribbons are drawn.
        let mut ev = run(&mut g, &mut now, 20.0, 30.0);
        ev.extend(run(&mut g, &mut now, 60.0, 300.0));
        assert!(ev.contains(&GovernorEvent::ProposeLowPower));
        assert!(
            ev.iter().all(|e| !matches!(e, GovernorEvent::Ribbons(_))),
            "{ev:?}"
        );
        assert_eq!(g.ribbon_detail(), RibbonDetail::Full);
        assert_eq!(g.level(), QualityLevel::Full);
    }

    /// Highways at rest (no pulses wanted): `Calm` would draw what `Full`
    /// draws, so the first ribbon step goes straight to `Thin`, and back.
    #[test]
    fn calm_is_skipped_when_no_pulses_move() {
        let (mut g, mut now) = settled();
        g.set_ribbons_shown(true);
        let ev = run(&mut g, &mut now, 40.0, 6.0);
        assert_eq!(
            ev[..2],
            [
                GovernorEvent::Ribbons(RibbonDetail::Thin),
                GovernorEvent::StepDown(QualityLevel::BloomHalf),
            ]
        );
        let ev = run(&mut g, &mut now, 60.0, 200.0);
        assert_eq!(ev.last(), Some(&GovernorEvent::Ribbons(RibbonDetail::Full)));
        assert!(!ev.contains(&GovernorEvent::Ribbons(RibbonDetail::Calm)));
        g.set_pulses_wanted(true);
        run(&mut g, &mut now, 40.0, 2.5);
        assert_eq!(g.ribbon_detail(), RibbonDetail::Calm);
        g.reset_ribbons();
        assert_eq!(g.ribbon_detail(), RibbonDetail::Full);
    }

    #[test]
    fn ribbon_detail_steps() {
        assert!(RibbonDetail::Full > RibbonDetail::Calm);
        assert_eq!(RibbonDetail::Full.down(), Some(RibbonDetail::Calm));
        assert_eq!(RibbonDetail::Thin.down(), None);
        assert_eq!(RibbonDetail::Thin.up(), Some(RibbonDetail::Calm));
        assert_eq!(RibbonDetail::Full.up(), None);
        assert!(RibbonDetail::Full.pulses() && !RibbonDetail::Calm.pulses());
        assert_eq!(RibbonDetail::Thin.keep(150), 75);
        assert_eq!(RibbonDetail::Thin.keep(5), 3);
        assert_eq!(RibbonDetail::Calm.keep(150), 150);
        assert!(RibbonDetail::Thin.width() < RibbonDetail::Calm.width());
    }

    #[test]
    fn bad_intervals_are_ignored() {
        let (mut g, mut now) = settled();
        for dt in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
            now += 16.0;
            assert_eq!(g.on_frame(now, dt), None);
        }
        assert_eq!(g.level(), QualityLevel::Full);
    }

    #[test]
    fn ladder_limits_quality() {
        let high = RenderQuality::HIGH;
        assert_eq!(QualityLevel::Full.limit(high), high);
        assert_eq!(QualityLevel::BloomHalf.limit(high).bloom, Bloom::Half);
        let nb = QualityLevel::NoBloom.limit(high);
        assert_eq!(
            (nb.bloom, nb.aa, nb.hdr),
            (Bloom::Off, AntiAliasing::Msaa4, true)
        );
        let na = QualityLevel::NoAa.limit(high);
        assert_eq!(
            (na.bloom, na.aa, na.hdr),
            (Bloom::Off, AntiAliasing::Off, true)
        );
        // The ladder never adds what the setting lacks.
        let off = RenderQuality {
            bloom: Bloom::Off,
            ..high
        };
        assert_eq!(QualityLevel::Full.limit(off).bloom, Bloom::Off);
        assert_eq!(
            QualityLevel::Full.limit(RenderQuality::LOW),
            RenderQuality::LOW
        );
        for (i, l) in QualityLevel::LADDER.into_iter().enumerate() {
            assert_eq!(l.down(), QualityLevel::LADDER.get(i + 1).copied());
            if let Some(d) = l.down() {
                assert_eq!(d.up(), Some(l));
                assert!(d < l);
            }
        }
        let names: Vec<_> = QualityLevel::LADDER.iter().map(|l| l.name()).collect();
        assert_eq!(names, ["full", "bloom-half", "no-bloom", "no-aa"]);
    }

    #[test]
    fn range_from_what_is_drawn() {
        let with = |q: RenderQuality| QualityLevel::range(move |l| l.limit(q));
        use QualityLevel::*;
        assert_eq!(with(RenderQuality::HIGH), (Full, NoAa));
        // Bloom off by the user, or no HDR: starts at NoBloom.
        let no_bloom = RenderQuality {
            bloom: Bloom::Off,
            ..RenderQuality::HIGH
        };
        assert_eq!(with(no_bloom), (NoBloom, NoAa));
        // Half bloom asked for: the top is BloomHalf.
        let half = RenderQuality {
            bloom: Bloom::Half,
            ..RenderQuality::HIGH
        };
        assert_eq!(with(half), (BloomHalf, NoAa));
        // No MSAA: the floor is NoBloom.
        let no_aa = RenderQuality {
            aa: AntiAliasing::Off,
            ..RenderQuality::HIGH
        };
        assert_eq!(with(no_aa), (Full, NoBloom));
        // Nothing to step: one rung.
        assert_eq!(with(RenderQuality::LOW), (NoAa, NoAa));
    }
}
