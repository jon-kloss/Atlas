//! `input`: how long forwarded pointer, wheel and key events take from the
//! web layer to the renderer's input queue (SDD 18.8 and 19, decision 0006).
//!
//! The measurement runs inside the shell (`atlas-app --bench input`), because
//! only the shell has a webview. This module holds everything that does not
//! need one: the clock-offset estimator, the error bound and the report, so
//! they are unit-tested here. The registered suite only says where to run it.
//!
//! # Clocks
//!
//! The start stamp is taken in JavaScript (`performance.timeOrigin +
//! performance.now()`, milliseconds) and the end stamp in Rust (milliseconds
//! since the shell started). They are different clocks in different
//! processes. The page samples both with round trips: it stamps `t0`, asks
//! Rust for its clock (`t_rust`), stamps `t3`. The sample with the smallest
//! round trip in each window gives the offset, as NTP does:
//! `offset = t_rust - (t0 + t3) / 2`, uncertain by half its round trip.
//!
//! # Error bound
//!
//! `error = max half round trip of the estimates + 2 × JavaScript timer step
//! plus drift`. The timer step enters twice: once in the event's own start stamp
//! and once in the clock samples. Drift is the largest change between two
//! neighbouring window estimates that their own uncertainty does not explain.
//! The verdict is [`crate::verdict_with_error`]: a p99 that is not clear of
//! the 4 ms budget by more than the error is inconclusive, never a pass.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::{Budget, Comparison, Context, Measurement, Report, Stats, Suite};

pub struct Input;

/// SDD 19, decision 0006: p99 at most 4 ms.
pub const BUDGET_MS: f64 = 4.0;
/// Decision 0006: at least this many events of a kind before a verdict.
pub const MIN_EVENTS: usize = 10_000;
/// Width of one clock-offset window, in Rust milliseconds.
pub const WINDOW_MS: f64 = 5_000.0;

/// Event kinds the budget is stated for (decision 0006).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Pointer,
    Wheel,
    Key,
}

impl EventKind {
    pub const ALL: [Self; 3] = [Self::Pointer, Self::Wheel, Self::Key];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Wheel => "wheel",
            Self::Key => "key",
        }
    }
}

/// Whether the user made the event or the page dispatched it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Real,
    Synthetic,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::Real, Self::Synthetic];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Real => "real",
            Self::Synthetic => "synthetic",
        }
    }
}

/// One clock round trip, all in milliseconds: page before, Rust, page after.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClockSample {
    pub t0: f64,
    pub t_rust: f64,
    pub t3: f64,
}

impl ClockSample {
    fn rtt(&self) -> f64 {
        self.t3 - self.t0
    }
    fn offset(&self) -> f64 {
        self.t_rust - (self.t0 + self.t3) * 0.5
    }
    fn valid(&self) -> bool {
        self.t0.is_finite() && self.t_rust.is_finite() && self.t3.is_finite() && self.rtt() >= 0.0
    }
}

/// Rust clock minus page clock near `rust_ms`, uncertain by `half_rtt_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffsetEstimate {
    pub rust_ms: f64,
    pub offset_ms: f64,
    pub half_rtt_ms: f64,
}

/// One estimate per [`WINDOW_MS`] window of Rust time that holds samples:
/// the sample with the smallest round trip. Invalid samples (non-finite, or
/// a negative round trip) are ignored. Sorted by time.
#[must_use]
pub fn estimate_offsets(samples: &[ClockSample], window_ms: f64) -> Vec<OffsetEstimate> {
    let window_ms = if window_ms > 0.0 {
        window_ms
    } else {
        WINDOW_MS
    };
    let mut best: BTreeMap<i64, ClockSample> = BTreeMap::new();
    for s in samples.iter().filter(|s| s.valid()) {
        let w = (s.t_rust / window_ms).floor() as i64;
        let keep = best.get(&w).is_none_or(|b| s.rtt() < b.rtt());
        if keep {
            best.insert(w, *s);
        }
    }
    best.values()
        .map(|s| OffsetEstimate {
            rust_ms: s.t_rust,
            offset_ms: s.offset(),
            half_rtt_ms: s.rtt() * 0.5,
        })
        .collect()
}

/// Offset estimates plus the page's timer step: converts page stamps to Rust
/// time and states how wrong that can be.
#[derive(Clone, Debug, PartialEq)]
pub struct ClockModel {
    pub estimates: Vec<OffsetEstimate>,
    pub timer_step_ms: f64,
}

impl ClockModel {
    #[must_use]
    pub fn new(samples: &[ClockSample], timer_step_ms: f64) -> Self {
        Self {
            estimates: estimate_offsets(samples, WINDOW_MS),
            timer_step_ms,
        }
    }

    /// The estimate nearest in time to `rust_ms`, if there is any.
    #[must_use]
    pub fn offset_at(&self, rust_ms: f64) -> Option<&OffsetEstimate> {
        let i = self.estimates.partition_point(|e| e.rust_ms < rust_ms);
        let after = self.estimates.get(i);
        let before = i.checked_sub(1).and_then(|j| self.estimates.get(j));
        match (before, after) {
            (Some(b), Some(a)) => Some(if rust_ms - b.rust_ms <= a.rust_ms - rust_ms {
                b
            } else {
                a
            }),
            (b, a) => b.or(a),
        }
    }

    /// Largest change between neighbouring estimates beyond their combined
    /// uncertainty: clock drift the windows did not absorb.
    #[must_use]
    pub fn drift_ms(&self) -> f64 {
        self.estimates
            .windows(2)
            .map(|w| {
                ((w[1].offset_ms - w[0].offset_ms).abs() - (w[0].half_rtt_ms + w[1].half_rtt_ms))
                    .max(0.0)
            })
            .fold(0.0, f64::max)
    }

    #[must_use]
    pub fn max_half_rtt_ms(&self) -> f64 {
        self.estimates
            .iter()
            .map(|e| e.half_rtt_ms)
            .fold(0.0, f64::max)
    }

    /// Error bound of one latency value; `None` without any estimate or with
    /// an unknown timer step.
    #[must_use]
    pub fn error_ms(&self) -> Option<f64> {
        if self.estimates.is_empty() || self.timer_step_ms.is_nan() || self.timer_step_ms < 0.0 {
            return None;
        }
        Some(self.max_half_rtt_ms() + 2.0 * self.timer_step_ms + self.drift_ms())
    }

    /// Latency of an event stamped `t_js` on the page and `t_rust` in Rust.
    #[must_use]
    pub fn latency_ms(&self, t_js: f64, t_rust: f64) -> Option<f64> {
        self.offset_at(t_rust)
            .map(|e| t_rust - (t_js + e.offset_ms))
    }
}

/// One event as it reached the renderer's input queue.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arrival {
    pub kind: EventKind,
    pub source: Source,
    /// Page clock when the JavaScript handler started, ms.
    pub t_js: f64,
    /// Rust clock when the event reached the queue on the main thread, ms.
    pub t_rust: f64,
    /// The transport handler itself ran on the main thread, so the end
    /// stamp is the enqueue on arrival. Otherwise it is the main thread
    /// picking the event up from the transport's thread.
    pub on_main_thread: bool,
    /// Rust clock when the event reached the process, ms, where the shell can
    /// see it: the WebSocket reader thread. `None` for the IPC paths, whose
    /// handler is the first Rust code to see the event (#50).
    #[serde(default)]
    pub t_arrive: Option<f64>,
}

/// One pass of the shell's render loop on the main thread, Rust clock ms
/// (#50). Informational: it says where the main thread was while forwarded
/// events waited for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameSpan {
    /// The loop pass started (before input was drained).
    pub start: f64,
    /// The pass ended.
    pub end: f64,
    /// Level-of-detail selection, ms.
    pub select_ms: f64,
    /// Getting the surface texture started, Rust clock ms; `None` when the
    /// pass did not call the renderer.
    pub acquire_start: Option<f64>,
    /// Getting the surface texture, ms.
    pub acquire_ms: f64,
    /// Uniforms, encoding and submit, ms.
    pub encode_ms: f64,
    /// Presenting, ms (with the swap-chain thread: handing the frame over).
    pub present_ms: f64,
    /// With the swap-chain thread (#50): time the swap-chain thread waited for this
    /// pass's texture, off the main thread, ms. Zero without it.
    #[serde(default)]
    pub surface_acquire_ms: f64,
    /// Why the renderer drew nothing in this pass (`occluded`, `timeout`,
    /// ...); `None` when it drew or was not called.
    #[serde(default)]
    pub skipped: Option<String>,
}

impl FrameSpan {
    fn acquire(&self) -> Option<(f64, f64)> {
        self.acquire_start.map(|a| (a, a + self.acquire_ms))
    }
}

/// One transport's share of a run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransportRun {
    /// `invoke`, `post-message` or `websocket`.
    pub transport: String,
    pub arrivals: Vec<Arrival>,
    pub clock: Vec<ClockSample>,
    /// Smallest non-zero step of `performance.now()` the page observed, ms.
    pub timer_step_ms: f64,
    pub cross_origin_isolated: bool,
    /// Handler start to reply on the page, per event, ms.
    pub rtt_ms: Vec<(EventKind, Source, f64)>,
    /// Events the page sent, per kind and source.
    pub sent: BTreeMap<(EventKind, Source), u64>,
    /// How messages actually arrived (`fetch`, `post-message`, `websocket`),
    /// counted on the Rust side.
    pub paths: BTreeMap<String, u64>,
    /// Real-input period the user was asked for, seconds.
    pub real_secs: f64,
    /// The render loop's passes while this transport ran, in time order.
    pub frames: Vec<FrameSpan>,
    /// Main-thread time in the shell's own input handler per event, ms
    /// (decode and enqueue; WebKit's and Tauri's share is not in it).
    pub handler_ms: Vec<f64>,
    /// The page's synthetic generator, per timer tick: how far behind its
    /// schedule it was, ms, and how many events it dispatched at once.
    pub generator_ticks: Vec<(f64, u32)>,
    /// Time the page was hidden (`document.visibilityState`) during this
    /// transport, ms; `None` when the page did not say.
    pub page_hidden_ms: Option<f64>,
    /// Event slots the generator dropped instead of catching up (only with
    /// `--no-catch-up`).
    pub generator_dropped: u64,
    /// Measurement attempts discarded because the window was hidden or
    /// covered during them; the numbers come from the attempt after (#50).
    pub restarts: u32,
}

/// A whole `--bench input` run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputRun {
    pub transports: Vec<TransportRun>,
    pub buildings: u32,
    pub layering: String,
    pub synthetic_per_kind: u32,
    pub synthetic_rate_hz: u32,
    /// Frames drawn while the run lasted, so a reader can see the scene was
    /// busy.
    pub frames_drawn: u64,
    pub run_secs: f64,
    /// The surface's present mode (`Fifo` is vsync), when a renderer ran.
    pub present_mode: Option<String>,
    /// Whether the swap-chain thread acquired and presented (`on`), or why
    /// not (`off: ...`, `lost: ...`); decision 0025.
    pub surface_thread: Option<String>,
    /// `--input-present-mode` as given (`vsync` for a gate run).
    pub input_present_mode: String,
    /// Non-default run options, one short slug each (`no-vsync`). Empty for
    /// a gate run. A report with any is a diagnostic run: [`is_diagnostic`]
    /// says so and the gate ignores it (#50).
    pub diagnostic: Vec<String>,
}

/// Whether an input report is a diagnostic run (non-default options, #50),
/// which must never fill a gate row.
#[must_use]
pub fn is_diagnostic(report: &Report) -> bool {
    report.suite == "input"
        && report
            .params
            .get("diagnostic")
            .and_then(|d| d.as_array())
            .is_some_and(|d| !d.is_empty())
}

fn budget() -> Budget {
    Budget {
        limit: BUDGET_MS,
        comparison: Comparison::Le,
        source: "SDD 19, decision 0006 (p99, overlay layout per decision 0009)".into(),
    }
}

/// The report for a finished run. Pure, so the verdict logic is testable.
#[must_use]
pub fn build_report(ctx: &Context, run: &InputRun) -> Report {
    let mut r = ctx.new_report("input");
    let mut per_transport = serde_json::Map::new();
    for t in &run.transports {
        let clock = ClockModel::new(&t.clock, t.timer_step_ms);
        let error = clock.error_ms();
        let on_main = t.arrivals.iter().filter(|a| a.on_main_thread).count();
        let main_share = if t.arrivals.is_empty() {
            0.0
        } else {
            on_main as f64 / t.arrivals.len() as f64
        };
        per_transport.insert(
            t.transport.clone(),
            serde_json::json!({
                "cross_origin_isolated": t.cross_origin_isolated,
                "timer_step_ms": t.timer_step_ms,
                "clock_samples": t.clock.len(),
                "offset_windows": clock.estimates.len(),
                "paths": t.paths,
                "real_secs": t.real_secs,
                "end_point": end_point(main_share),
            }),
        );
        let name = &t.transport;
        let m = |id: String, unit: &str, v: f64| Measurement::new(&id, unit, v, None, None);
        if t.timer_step_ms.is_finite() {
            r.measurements
                .push(m(format!("timer_step.{name}"), "ms", t.timer_step_ms));
        }
        if let Some(e) = error {
            r.measurements.push(m(format!("error.{name}"), "ms", e));
            r.measurements.push(m(
                format!("offset_half_rtt.{name}"),
                "ms",
                clock.max_half_rtt_ms(),
            ));
            r.measurements
                .push(m(format!("clock_drift.{name}"), "ms", clock.drift_ms()));
        }
        r.measurements
            .push(m(format!("main_thread_share.{name}"), "ratio", main_share));

        for source in Source::ALL {
            for kind in EventKind::ALL {
                let key = format!("{name}.{}.{}", source.as_str(), kind.as_str());
                let group = t
                    .arrivals
                    .iter()
                    .filter(|a| a.kind == kind && a.source == source);
                let received = group.clone().count();
                let sent = t.sent.get(&(kind, source)).copied().unwrap_or(0);
                if received == 0 && sent == 0 {
                    continue;
                }
                let mut lat: Vec<f64> = group
                    .filter_map(|a| clock.latency_ms(a.t_js, a.t_rust))
                    .filter(|v| v.is_finite())
                    .collect();
                let b = (received >= MIN_EVENTS).then(budget);
                if let Some(stats) = Stats::from_samples(&mut lat) {
                    let p99 = stats.p99;
                    r.measurements.push(match error {
                        Some(e) => Measurement::with_error(
                            &format!("latency.{key}"),
                            "ms",
                            p99,
                            e,
                            b,
                            Some(stats),
                        ),
                        None => Measurement::new(
                            &format!("latency.{key}"),
                            "ms",
                            p99,
                            None,
                            Some(stats),
                        ),
                    });
                }
                r.measurements.push(Measurement::new(
                    &format!("events.{key}"),
                    "count",
                    received as f64,
                    None,
                    None,
                ));
                r.measurements.push(Measurement::new(
                    &format!("lost.{key}"),
                    "count",
                    sent.saturating_sub(received as u64) as f64,
                    Some(Budget {
                        limit: 0.0,
                        comparison: Comparison::Le,
                        source: "#12: no forwarded event is lost".into(),
                    }),
                    None,
                ));
                let mut half: Vec<f64> = t
                    .rtt_ms
                    .iter()
                    .filter(|(k, s, v)| *k == kind && *s == source && v.is_finite())
                    .map(|(_, _, v)| v * 0.5)
                    .collect();
                if let Some(stats) = Stats::from_samples(&mut half) {
                    // Both stamps are on the page clock: the error is two
                    // timer steps, halved with the round trip. No verdict:
                    // half a round trip is an estimate, not the measured span.
                    let id = format!("rtt_half.{key}");
                    r.measurements.push(if t.timer_step_ms >= 0.0 {
                        Measurement::with_error(
                            &id,
                            "ms",
                            stats.p99,
                            t.timer_step_ms,
                            None,
                            Some(stats),
                        )
                    } else {
                        Measurement::new(&id, "ms", stats.p99, None, Some(stats))
                    });
                }
            }
        }

        diagnose(&mut r, t, &clock);
        r.notes.push(transport_note(t, &clock, error, main_share));
    }
    r.params = serde_json::json!({
        "buildings": run.buildings,
        "layering": run.layering,
        "synthetic_per_kind": run.synthetic_per_kind,
        "synthetic_rate_hz": run.synthetic_rate_hz,
        "frames_drawn": run.frames_drawn,
        "run_secs": run.run_secs,
        "min_events_for_verdict": MIN_EVENTS,
        "offset_window_ms": WINDOW_MS,
        "present_mode": run.present_mode,
        "surface_thread": run.surface_thread,
        "input_present_mode": run.input_present_mode,
        "diagnostic": run.diagnostic,
        "transports": per_transport,
    });
    r.notes.push(
        "latency.<transport>.<source>.<kind>: value is p99 in ms from the JavaScript handler \
         start to the event reaching the renderer's input queue on the main thread (decision \
         0006). A verdict needs at least 10,000 events of the kind. It passes only if p99 plus \
         the error bound is at most 4 ms, fails only if p99 minus the error is above 4 ms, and \
         is inconclusive otherwise."
            .into(),
    );
    if run.transports.iter().any(|t| t.transport == "websocket") {
        r.notes.push(
            "websocket: a local socket on 127.0.0.1 is a security surface the SDD does not plan \
             for (SDD 20). Its numbers are evidence for comparison, not a recommendation; making \
             it the default needs Jon's sign-off."
                .into(),
        );
    }
    r.notes.push(
        "rtt_half.*: half the page-measured round trip (handler start to reply), on one clock, \
         given without a verdict. For invoke and post-message the reply leaves after the main \
         thread enqueued the event, so it is an upper-bound estimate. For websocket the reader \
         thread replies before the main thread picks the event up, so it leaves out that hop and \
         is NOT an upper bound."
            .into(),
    );
    if let Some(warning) = surface_thread_warning(run) {
        r.notes.insert(0, warning);
    }
    if !run.diagnostic.is_empty() {
        r.notes.insert(
            0,
            format!(
                "DIAGNOSTIC RUN ({}): not run the way the product runs, so it is not a gate run. \
                 The gate ignores it; its numbers compare against a default run of the same \
                 build.",
                run.diagnostic.join(", ")
            ),
        );
    }
    if run.transports.iter().any(|t| !t.frames.is_empty()) {
        r.notes.push(DIAGNOSTIC_NOTE.into());
    }
    r.notes.push(
        "error = max half round trip of the clock-offset estimates + 2 x observed page timer \
         step + unexplained drift between offset windows."
            .into(),
    );
    r
}

/// What the #50 diagnostics mean. None of them has a budget.
const DIAGNOSTIC_NOTE: &str = "Diagnostics (#50), no verdicts. main_loop.<transport>.<phase>: \
    main-thread time per pass of the render loop, ms (select = level-of-detail selection, \
    acquire = getting the surface texture, where a vsync-paced loop waits for the display, \
    encode = uniforms, encoding and submit, present, busy = the whole pass, between = from the \
    end of one pass to the start of the next: idle, or running event handlers). \
    Phases and acquire_wait_share cover every pass that called the renderer, drawn or skipped; \
    frames_drawn.<transport> counts the drawn ones and frames_skipped.<transport>.<reason> the \
    others (occluded = the system reported the window not visible). frame_interval.<transport>: \
    start to start of drawn passes, ms; refresh_hz_estimate is 1000 / its p50, the display rate \
    only while acquire waits (acquire_wait_share near 1). handler_ms.<transport>: main-thread \
    time in the shell's own input handler per event (WebKit's and Tauri's share not included). \
    generator_lag.<transport>: how far behind schedule the page's synthetic generator was at each \
    timer tick, ms; generator_burst.<transport>: events it dispatched in that tick (it catches up \
    in one burst unless run with --no-catch-up, which drops the overdue slots and counts them in \
    generator_dropped). page_hidden_ms.<transport>: time the page was hidden. restarts.<transport>: measurement attempts discarded because the window was hidden or covered (the numbers are from the attempt after). \
    frame_overlap.<transport>.<source>: per event, how much of its measured span (page stamp \
    converted to the Rust clock, to the enqueue) the main thread spent inside a render-loop pass, \
    ms; acquire_overlap is the part inside acquire; outside_frame is the rest of the span. If \
    the main thread being busy explains the latency, frame_overlap is most of it. \
    surface_acquire.<transport>: with the swap-chain thread (the default; params.surface_thread), the swap-chain thread's wait for each \
    texture, off the main thread, ms (acquire is then near zero on the main thread). \
    process_wait.<transport>.<source>: from the transport's own thread receiving the event to the \
    main thread enqueueing it, ms, for events received off the main thread (the websocket \
    reader; the IPC paths' first Rust code is already on the main thread). Overlaps carry the \
    same clock error as the latency; an event whose estimated latency is negative (clock \
    error) counts as a zero-length span.";

/// A loud note when the swap-chain thread (the default, decision 0025) did
/// not run for the whole run although it was not turned off on purpose: the
/// numbers then show the main thread waiting for the display. Informational:
/// verdicts and the gate's choice of report are unchanged.
#[must_use]
pub fn surface_thread_warning(run: &InputRun) -> Option<String> {
    let state = run.surface_thread.as_deref()?;
    let on_purpose = state == "on" || state.starts_with("off: --no-surface-thread");
    (!on_purpose).then(|| {
        format!(
            "WARNING surface thread: {state}. Decision 0025 makes the swap-chain thread the \
             default; this run did not use it throughout, so it does not show the shell as \
             shipped. Run again."
        )
    })
}

/// How [`window_warning`]'s note for `transport` starts.
#[must_use]
pub fn window_warning_prefix(transport: &str) -> String {
    format!("WARNING {transport}: ")
}

/// Whether `report` carries the hidden or occluded window warning for
/// `transport` (decision 0026: the gate reads such a run as not valid).
#[must_use]
pub fn has_window_warning(report: &Report, transport: &str) -> bool {
    let prefix = window_warning_prefix(transport);
    report.notes.iter().any(|n| n.starts_with(&prefix))
}

/// Share of skipped passes above which a transport's run is flagged (#50).
pub const SKIPPED_SHARE_WARN: f64 = 0.02;

/// A loud note when the window was probably not in front while `t` ran:
/// passes skipped (occluded, time-outs) above [`SKIPPED_SHARE_WARN`], or the
/// page reported itself hidden. The report's verdicts are unchanged, but the
/// gate reads an `invoke` run with this note as not valid (decision 0026)
/// through [`has_window_warning`]: keep the note starting with
/// [`window_warning_prefix`].
#[must_use]
pub fn window_warning(t: &TransportRun) -> Option<String> {
    let called = t
        .frames
        .iter()
        .filter(|s| s.acquire_start.is_some())
        .count();
    let skipped = t
        .frames
        .iter()
        .filter(|s| s.acquire_start.is_some() && s.skipped.is_some())
        .count();
    let share = if called == 0 {
        0.0
    } else {
        skipped as f64 / called as f64
    };
    let hidden = t.page_hidden_ms.unwrap_or(0.0);
    (share > SKIPPED_SHARE_WARN || hidden > 0.0).then(|| {
        format!(
            "{}{:.0}% of render passes were skipped (see frames_skipped) and the page \
             was hidden for {hidden:.0} ms. The window was probably not in front for part of \
             this transport, so its numbers do not show the shell as used; run again with the \
             window in front.",
            window_warning_prefix(&t.transport),
            share * 100.0
        )
    })
}

/// Acquire time above which a pass counts as having waited for the display.
const ACQUIRE_WAIT_MS: f64 = 0.5;

/// Total length of `[a, b]` covered by `spans` (sorted by start, not
/// overlapping each other).
fn overlap(spans: &[(f64, f64)], a: f64, b: f64) -> f64 {
    if b <= a {
        return 0.0;
    }
    let first = spans.partition_point(|&(_, end)| end <= a);
    spans[first..]
        .iter()
        .take_while(|&&(start, _)| start < b)
        .map(|&(start, end)| (end.min(b) - start.max(a)).max(0.0))
        .sum()
}

/// The #50 diagnostics for one transport: where the main thread spent each
/// pass and how much of each event's span it spent there.
fn diagnose(r: &mut Report, t: &TransportRun, clock: &ClockModel) {
    let name = &t.transport;
    let stat = |r: &mut Report, id: String, unit: &str, mut v: Vec<f64>| {
        v.retain(|x| x.is_finite());
        if let Some(stats) = Stats::from_samples(&mut v) {
            r.measurements
                .push(Measurement::new(&id, unit, stats.p99, None, Some(stats)));
        }
    };
    if !t.frames.is_empty() {
        let f = &t.frames;
        type Phase = fn(&FrameSpan) -> f64;
        let phases: [(&str, Phase); 5] = [
            ("select", |s| s.select_ms),
            ("acquire", |s| s.acquire_ms),
            ("encode", |s| s.encode_ms),
            ("present", |s| s.present_ms),
            ("busy", |s| s.end - s.start),
        ];
        // Passes that called the renderer: their acquire may wait even when
        // the frame was then skipped.
        let called: Vec<&FrameSpan> = f.iter().filter(|s| s.acquire_start.is_some()).collect();
        let drawn: Vec<&FrameSpan> = called
            .iter()
            .copied()
            .filter(|s| s.skipped.is_none())
            .collect();
        let mut skips: BTreeMap<&str, u64> = BTreeMap::new();
        for s in &called {
            if let Some(why) = &s.skipped {
                *skips.entry(why.as_str()).or_insert(0) += 1;
            }
        }
        r.measurements.push(Measurement::new(
            &format!("frames_drawn.{name}"),
            "count",
            drawn.len() as f64,
            None,
            None,
        ));
        for (why, n) in skips {
            r.measurements.push(Measurement::new(
                &format!("frames_skipped.{name}.{why}"),
                "count",
                n as f64,
                None,
                None,
            ));
        }
        for (phase, get) in phases {
            let v = if phase == "busy" {
                f.iter().map(get).collect()
            } else {
                called.iter().map(|s| get(s)).collect()
            };
            stat(r, format!("main_loop.{name}.{phase}"), "ms", v);
        }
        // Main thread outside the loop: idle, or running event handlers.
        stat(
            r,
            format!("main_loop.{name}.between"),
            "ms",
            f.windows(2).map(|w| w[1].start - w[0].end).collect(),
        );
        let intervals: Vec<f64> = drawn.windows(2).map(|w| w[1].start - w[0].start).collect();
        let p50 = Stats::from_samples(&mut intervals.clone()).map(|s| s.p50);
        stat(r, format!("frame_interval.{name}"), "ms", intervals);
        if let Some(p50) = p50.filter(|p| *p > 0.0) {
            r.measurements.push(Measurement::new(
                &format!("refresh_hz_estimate.{name}"),
                "Hz",
                1000.0 / p50,
                None,
                None,
            ));
        }
        if !called.is_empty() {
            let waited = called
                .iter()
                .filter(|s| s.acquire_ms >= ACQUIRE_WAIT_MS)
                .count();
            r.measurements.push(Measurement::new(
                &format!("acquire_wait_share.{name}"),
                "ratio",
                waited as f64 / called.len() as f64,
                None,
                None,
            ));
        }
        r.measurements.push(Measurement::new(
            &format!("main_loop_passes.{name}"),
            "count",
            f.len() as f64,
            None,
            None,
        ));
        // Skipped passes too: a timed-out acquire is the long wait.
        let off_main: Vec<f64> = called.iter().map(|s| s.surface_acquire_ms).collect();
        if off_main.iter().any(|v| *v > 0.0) {
            stat(r, format!("surface_acquire.{name}"), "ms", off_main);
        }
        let busy: Vec<(f64, f64)> = f.iter().map(|s| (s.start, s.end)).collect();
        let acquire: Vec<(f64, f64)> = f.iter().filter_map(FrameSpan::acquire).collect();
        for source in Source::ALL {
            let spans: Vec<(f64, f64)> = t
                .arrivals
                .iter()
                .filter(|a| a.source == source)
                .filter_map(|a| {
                    let lat = clock.latency_ms(a.t_js, a.t_rust)?;
                    // A negative estimate is clock error: a zero-length span.
                    lat.is_finite()
                        .then_some((a.t_rust - lat.max(0.0), a.t_rust))
                })
                .collect();
            if spans.is_empty() {
                continue;
            }
            let key = format!("{name}.{}", source.as_str());
            let in_frame: Vec<f64> = spans.iter().map(|&(a, b)| overlap(&busy, a, b)).collect();
            let outside: Vec<f64> = spans
                .iter()
                .zip(&in_frame)
                .map(|(&(a, b), o)| (b - a) - o)
                .collect();
            stat(r, format!("frame_overlap.{key}"), "ms", in_frame);
            stat(
                r,
                format!("acquire_overlap.{key}"),
                "ms",
                spans
                    .iter()
                    .map(|&(a, b)| overlap(&acquire, a, b))
                    .collect(),
            );
            stat(r, format!("outside_frame.{key}"), "ms", outside);
        }
    }
    if !t.handler_ms.is_empty() {
        stat(r, format!("handler_ms.{name}"), "ms", t.handler_ms.clone());
    }
    if !t.generator_ticks.is_empty() {
        stat(
            r,
            format!("generator_lag.{name}"),
            "ms",
            t.generator_ticks.iter().map(|&(lag, _)| lag).collect(),
        );
        stat(
            r,
            format!("generator_burst.{name}"),
            "count",
            t.generator_ticks
                .iter()
                .map(|&(_, n)| f64::from(n))
                .collect(),
        );
        r.measurements.push(Measurement::new(
            &format!("generator_dropped.{name}"),
            "count",
            t.generator_dropped as f64,
            None,
            None,
        ));
    }
    if let Some(warning) = window_warning(t) {
        r.notes.push(warning);
    }
    r.measurements.push(Measurement::new(
        &format!("restarts.{name}"),
        "count",
        f64::from(t.restarts),
        None,
        None,
    ));
    if t.restarts > 0 {
        r.notes.push(format!(
            "{name}: measured on attempt {}: {} earlier attempt(s) were discarded because the \
             window was hidden or covered during them.",
            t.restarts + 1,
            t.restarts
        ));
    }
    if let Some(hidden) = t.page_hidden_ms {
        r.measurements.push(Measurement::new(
            &format!("page_hidden_ms.{name}"),
            "ms",
            hidden,
            None,
            None,
        ));
    }
    for source in Source::ALL {
        let waits: Vec<f64> = t
            .arrivals
            .iter()
            .filter(|a| a.source == source)
            .filter_map(|a| a.t_arrive.map(|x| a.t_rust - x))
            .collect();
        if !waits.is_empty() {
            stat(
                r,
                format!("process_wait.{name}.{}", source.as_str()),
                "ms",
                waits,
            );
        }
    }
}

fn end_point(main_share: f64) -> &'static str {
    if main_share >= 1.0 {
        "enqueue on arrival (handler ran on the main thread)"
    } else if main_share <= 0.0 {
        "main thread picked the event up from the transport's thread"
    } else {
        "mixed: see main_thread_share"
    }
}

fn transport_note(t: &TransportRun, clock: &ClockModel, error: Option<f64>, share: f64) -> String {
    let error = error.map_or_else(
        || "no clock samples: latencies carry no error bound and no verdict".to_owned(),
        |e| format!("error bound {e:.3} ms"),
    );
    format!(
        "{}: end point: {}; page timer step {:.3} ms, cross-origin isolated: {}; {} clock \
         samples in {} windows; {error}.",
        t.transport,
        end_point(share),
        t.timer_step_ms,
        t.cross_origin_isolated,
        t.clock.len(),
        clock.estimates.len(),
    )
}

impl Suite for Input {
    fn name(&self) -> &'static str {
        "input"
    }

    fn run(&self, _ctx: &Context) -> Result<Report> {
        bail!(
            "the input suite needs the shell's webview: run \
             `atlas-app --bench input --host-label <label>` (see docs/reports/m0/input-run.md)"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    /// Deterministic generator, so the tests need no dependency.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A page clock that runs `skew` fast, starts `offset` ms off and is
    /// floored to `step` ms like a coarsened `performance.now()`.
    struct PageClock {
        offset: f64,
        skew: f64,
        step: f64,
    }
    impl PageClock {
        fn at(&self, rust_ms: f64) -> f64 {
            let raw = rust_ms * (1.0 + self.skew) - self.offset;
            if self.step > 0.0 {
                (raw / self.step).floor() * self.step
            } else {
                raw
            }
        }
    }

    fn sampled(page: &PageClock, rng: &mut Lcg, until_ms: f64) -> Vec<ClockSample> {
        let mut out = Vec::new();
        let mut t = 0.0;
        while t < until_ms {
            for _ in 0..8 {
                // Asymmetric legs: 0.05 to 2 ms out, 0.05 to 0.5 ms back.
                let out_leg = 0.05 + rng.next() * 1.95;
                let back_leg = 0.05 + rng.next() * 0.45;
                out.push(ClockSample {
                    t0: page.at(t),
                    t_rust: t + out_leg,
                    t3: page.at(t + out_leg + back_leg),
                });
                t += 3.0;
            }
            t += 1_000.0;
        }
        out
    }

    #[test]
    fn offset_estimator_recovers_a_skewed_coarse_clock_within_its_bound() {
        for (step, skew) in [(1.0, 20e-6), (0.1, -50e-6), (0.02, 0.0), (0.0, 5e-6)] {
            let page = PageClock {
                offset: 1.7e12, // timeOrigin is epoch milliseconds
                skew,
                step,
            };
            let mut rng = Lcg(42);
            let clock = ClockModel::new(&sampled(&page, &mut rng, 60_000.0), step);
            let error = clock.error_ms().unwrap();
            assert!(error < 2.0 * step + 2.5, "step {step}: error {error}");
            // Events with a known true one-way delay.
            for i in 0..2_000 {
                let sent = 13.0 + f64::from(i) * 29.0;
                let true_delay = 0.2 + rng.next() * 6.0;
                let measured = clock.latency_ms(page.at(sent), sent + true_delay).unwrap();
                assert!(
                    (measured - true_delay).abs() <= error,
                    "step {step} skew {skew}: true {true_delay} measured {measured} error {error}"
                );
            }
        }
    }

    #[test]
    fn best_sample_per_window_and_nearest_lookup() {
        let s = |t0: f64, t_rust: f64, t3: f64| ClockSample { t0, t_rust, t3 };
        let samples = [
            s(0.0, 105.0, 10.0),       // rtt 10, offset 100
            s(20.0, 121.0, 22.0),      // rtt 2, offset 100: best in window 0
            s(6000.0, 6203.0, 6004.0), // window 1, offset 201
            s(f64::NAN, 1.0, 2.0),
            s(5.0, 1.0, 4.0), // negative round trip
        ];
        let e = estimate_offsets(&samples, WINDOW_MS);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].offset_ms, 100.0);
        assert_eq!(e[0].half_rtt_ms, 1.0);
        assert_eq!(e[1].offset_ms, 201.0);
        let clock = ClockModel {
            estimates: e,
            timer_step_ms: 0.0,
        };
        assert_eq!(clock.offset_at(0.0).unwrap().offset_ms, 100.0);
        assert_eq!(clock.offset_at(3000.0).unwrap().offset_ms, 100.0);
        assert_eq!(clock.offset_at(4000.0).unwrap().offset_ms, 201.0);
        assert_eq!(clock.offset_at(1e9).unwrap().offset_ms, 201.0);
        // 101 ms jump, 1 + 2 ms explained by the round trips.
        assert_eq!(clock.drift_ms(), 98.0);
        assert!(ClockModel::new(&[], 1.0).error_ms().is_none());
        assert!(ClockModel::new(&samples, f64::NAN).error_ms().is_none());
    }

    fn arrivals(n: usize, kind: EventKind, source: Source, delay: f64) -> Vec<Arrival> {
        (0..n)
            .map(|i| {
                let t = 100.0 + i as f64;
                Arrival {
                    kind,
                    source,
                    t_js: t,
                    t_rust: t + delay,
                    on_main_thread: true,
                    t_arrive: None,
                }
            })
            .collect()
    }

    /// A transport whose page clock equals Rust's, with the given half round
    /// trip and timer step, so `error = half_rtt + 2 * step`.
    fn transport(delay: f64, half_rtt: f64, step: f64, n: usize) -> TransportRun {
        let mut t = TransportRun {
            transport: "invoke".into(),
            timer_step_ms: step,
            clock: vec![ClockSample {
                t0: 50.0 - half_rtt,
                t_rust: 50.0,
                t3: 50.0 + half_rtt,
            }],
            real_secs: 20.0,
            ..TransportRun::default()
        };
        for kind in EventKind::ALL {
            t.arrivals
                .extend(arrivals(n, kind, Source::Synthetic, delay));
            t.sent.insert((kind, Source::Synthetic), n as u64);
            t.rtt_ms
                .extend((0..n).map(|_| (kind, Source::Synthetic, 2.0 * delay)));
        }
        t.paths.insert("fetch".into(), 3 * n as u64);
        t
    }

    fn get<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("{id} missing"))
    }

    fn run_of(t: TransportRun) -> InputRun {
        InputRun {
            transports: vec![t],
            buildings: 1_000_000,
            layering: "child".into(),
            synthetic_per_kind: 10_000,
            synthetic_rate_hz: 1_000,
            frames_drawn: 1_800,
            run_secs: 30.0,
            present_mode: Some("Fifo".into()),
            surface_thread: Some("on".into()),
            input_present_mode: "vsync".into(),
            diagnostic: Vec::new(),
        }
    }

    #[test]
    fn verdicts_respect_the_error_bound() {
        let ctx = Context::new("test").unwrap();
        let id = "latency.invoke.synthetic.pointer";
        // error = 0.1 + 2 * 0.005 = 0.11
        let pass = build_report(&ctx, &run_of(transport(1.0, 0.1, 0.005, MIN_EVENTS)));
        assert_eq!(get(&pass, id).verdict, Verdict::Pass);
        assert!((get(&pass, id).error.unwrap() - 0.11).abs() < 1e-9);
        assert!((get(&pass, id).value - 1.0).abs() < 1e-9);
        // 1 ms WebKit step: error 2.1, p99 3 ms is not clear of 4 ms.
        let coarse = build_report(&ctx, &run_of(transport(3.0, 0.1, 1.0, MIN_EVENTS)));
        assert_eq!(get(&coarse, id).verdict, Verdict::Inconclusive);
        let fail = build_report(&ctx, &run_of(transport(4.2, 0.05, 0.05, MIN_EVENTS)));
        assert_eq!(get(&fail, id).verdict, Verdict::Fail);
        let edge = build_report(&ctx, &run_of(transport(3.88, 0.1, 0.005, MIN_EVENTS)));
        assert_eq!(get(&edge, id).verdict, Verdict::Pass);
        let over_edge = build_report(&ctx, &run_of(transport(3.92, 0.1, 0.005, MIN_EVENTS)));
        assert_eq!(get(&over_edge, id).verdict, Verdict::Inconclusive);
    }

    #[test]
    fn fewer_than_ten_thousand_events_get_no_verdict() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run_of(transport(1.0, 0.1, 0.005, MIN_EVENTS - 1)));
        let m = get(&r, "latency.invoke.synthetic.key");
        assert_eq!(m.verdict, Verdict::NoBudget);
        assert!(m.budget.is_none());
        assert_eq!(m.stats.as_ref().unwrap().count, MIN_EVENTS - 1);
    }

    #[test]
    fn lost_events_fail_and_counts_are_reported() {
        let ctx = Context::new("test").unwrap();
        let mut t = transport(1.0, 0.1, 0.005, 100);
        t.sent.insert((EventKind::Wheel, Source::Synthetic), 103);
        let r = build_report(&ctx, &run_of(t));
        assert_eq!(get(&r, "lost.invoke.synthetic.wheel").value, 3.0);
        assert_eq!(
            get(&r, "lost.invoke.synthetic.wheel").verdict,
            Verdict::Fail
        );
        assert_eq!(get(&r, "lost.invoke.synthetic.key").verdict, Verdict::Pass);
        assert_eq!(get(&r, "events.invoke.synthetic.pointer").value, 100.0);
        // Nothing real was sent: no real rows.
        assert!(!r.measurements.iter().any(|m| m.id.contains(".real.")));
    }

    #[test]
    fn rtt_half_is_reported_without_verdict() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run_of(transport(1.5, 0.1, 1.0, 50)));
        let m = get(&r, "rtt_half.invoke.synthetic.wheel");
        assert_eq!(m.verdict, Verdict::NoBudget);
        assert!((m.value - 1.5).abs() < 1e-9);
        assert_eq!(m.error, Some(1.0));
    }

    #[test]
    fn no_clock_samples_means_no_verdict_and_valid_json() {
        let ctx = Context::new("test").unwrap();
        let mut t = transport(1.0, 0.1, 0.005, MIN_EVENTS);
        t.clock.clear();
        let r = build_report(&ctx, &run_of(t));
        assert!(!r.measurements.iter().any(|m| m.id.starts_with("latency.")));
        assert!(!r.measurements.iter().any(|m| m.id.starts_with("error.")));
        assert!(r.notes.iter().any(|n| n.contains("no clock samples")));
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn unknown_timer_step_gives_no_verdict_and_valid_json() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run_of(transport(1.0, 0.1, f64::NAN, MIN_EVENTS)));
        let m = get(&r, "latency.invoke.synthetic.pointer");
        assert_eq!(m.verdict, Verdict::NoBudget);
        assert!(m.error.is_none());
        assert!(
            !r.measurements
                .iter()
                .any(|m| m.id.starts_with("timer_step."))
        );
        assert!(get(&r, "rtt_half.invoke.synthetic.key").error.is_none());
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn end_point_and_params_are_stated() {
        let ctx = Context::new("test").unwrap();
        let mut t = transport(1.0, 0.1, 0.005, 10);
        t.transport = "websocket".into();
        for a in &mut t.arrivals {
            a.on_main_thread = false;
        }
        let r = build_report(&ctx, &run_of(t));
        assert_eq!(get(&r, "main_thread_share.websocket").value, 0.0);
        assert!(r.notes[0].contains("picked the event up"), "{}", r.notes[0]);
        assert!(
            r.notes
                .iter()
                .any(|n| n.contains("security surface the SDD does not plan"))
        );
        assert_eq!(r.params["buildings"], 1_000_000);
        assert_eq!(r.params["transports"]["websocket"]["timer_step_ms"], 0.005);
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn diagnostic_runs_are_marked() {
        let ctx = Context::new("test").unwrap();
        let plain = build_report(&ctx, &run_of(transport(1.0, 0.1, 0.005, 10)));
        assert!(!is_diagnostic(&plain));
        assert_eq!(plain.params["input_present_mode"], "vsync");
        let mut run = run_of(transport(1.0, 0.1, 0.005, 10));
        run.input_present_mode = "no-vsync".into();
        run.diagnostic = vec!["no-vsync".into()];
        let r = build_report(&ctx, &run);
        assert!(is_diagnostic(&r));
        assert!(
            r.notes[0].starts_with("DIAGNOSTIC RUN (no-vsync)"),
            "{}",
            r.notes[0]
        );
        assert_eq!(r.params["diagnostic"][0], "no-vsync");
        // Verdicts are computed exactly as in a gate run.
        let m = get(&r, "latency.invoke.synthetic.key");
        assert_eq!(m.value, get(&plain, "latency.invoke.synthetic.key").value);
    }

    #[test]
    fn a_run_without_the_surface_thread_is_flagged_unless_asked_for() {
        let ctx = Context::new("test").unwrap();
        let mut run = run_of(transport(1.0, 0.1, 0.005, 10));
        for (state, flagged) in [
            ("on", false),
            ("off: --no-surface-thread", false),
            ("off: could not start (no threads)", true),
            ("lost: stopped during the run, then main thread", true),
            ("off: no renderer", true),
        ] {
            run.surface_thread = Some(state.into());
            let r = build_report(&ctx, &run);
            let warned = r.notes[0].starts_with("WARNING surface thread");
            assert_eq!(warned, flagged, "{state}");
            assert_eq!(r.params["surface_thread"], state);
        }
        run.surface_thread = None;
        assert!(
            surface_thread_warning(&run).is_none(),
            "older reports say nothing"
        );
    }

    #[test]
    fn restarts_are_counted_and_noted() {
        let mut t = transport(1.0, 0.1, 0.005, 10);
        t.restarts = 2;
        let r = build_report(&Context::new("test").unwrap(), &run_of(t));
        assert_eq!(get(&r, "restarts.invoke").value, 2.0);
        assert_eq!(get(&r, "restarts.invoke").verdict, Verdict::NoBudget);
        assert!(
            r.notes
                .iter()
                .any(|n| n.starts_with("invoke: measured on attempt 3"))
        );
    }

    #[test]
    fn an_occluded_or_hidden_run_is_flagged() {
        let mut t = transport(1.0, 0.1, 0.005, 10);
        let pass = |skipped: Option<&str>| FrameSpan {
            acquire_start: Some(0.0),
            skipped: skipped.map(str::to_owned),
            ..FrameSpan::default()
        };
        t.frames = vec![pass(None); 90];
        assert!(window_warning(&t).is_none());
        t.frames.extend(vec![pass(Some("occluded")); 10]);
        let w = window_warning(&t).unwrap();
        assert!(w.starts_with("WARNING invoke: 10% of render passes"), "{w}");
        t.frames.truncate(90);
        t.page_hidden_ms = Some(250.0);
        assert!(window_warning(&t).unwrap().contains("hidden for 250 ms"));
        let r = build_report(&Context::new("test").unwrap(), &run_of(t));
        assert!(r.notes.iter().any(|n| n.starts_with("WARNING invoke")));
        assert!(has_window_warning(&r, "invoke"));
        assert!(!has_window_warning(&r, "websocket"));
        // Verdicts are untouched.
        assert_eq!(
            get(&r, "latency.invoke.synthetic.key").verdict,
            Verdict::NoBudget
        );
    }

    #[test]
    fn overlap_sums_the_covered_part() {
        let spans = [(0.0, 2.0), (5.0, 8.0), (10.0, 11.0)];
        assert_eq!(overlap(&spans, 1.0, 6.0), 2.0);
        assert_eq!(overlap(&spans, 2.0, 5.0), 0.0);
        assert_eq!(overlap(&spans, -1.0, 20.0), 6.0);
        assert_eq!(overlap(&spans, 7.0, 7.5), 0.5);
        assert_eq!(overlap(&spans, 6.0, 1.0), 0.0);
        assert_eq!(overlap(&[], 0.0, 1.0), 0.0);
    }

    /// Events that wait for a main thread blocked in acquire: the overlap
    /// with the passes, and with acquire, is most of the span.
    #[test]
    fn diagnostics_attribute_the_wait_to_the_blocked_pass() {
        let ctx = Context::new("test").unwrap();
        // Delay 3 ms; clock offset zero, half rtt 0.1.
        let mut t = transport(3.0, 0.1, 0.005, 100);
        // Passes every 8 ms: 0.5 ms of work, then 7 ms in acquire, 0.5 ms more.
        let mut start = 0.0;
        while start < 1_000.0 {
            t.frames.push(FrameSpan {
                start,
                end: start + 8.0,
                select_ms: 0.2,
                acquire_start: Some(start + 0.5),
                acquire_ms: 7.0,
                encode_ms: 0.3,
                present_ms: 0.1,
                surface_acquire_ms: 0.0,
                skipped: None,
            });
            start += 8.0;
        }
        // A skipped pass counts as called, not as drawn, and the refresh
        // estimate ignores it.
        let last = t.frames.last().unwrap().clone();
        t.frames.push(FrameSpan {
            start: last.end + 0.1,
            end: last.end + 0.2,
            acquire_start: Some(last.end + 0.1),
            skipped: Some("occluded".into()),
            ..FrameSpan::default()
        });
        t.handler_ms = vec![0.05, 0.07];
        t.generator_ticks = vec![(0.5, 4), (12.0, 16)];
        t.page_hidden_ms = Some(0.0);
        // One websocket-style arrival with a known process wait.
        t.arrivals[0].t_arrive = Some(t.arrivals[0].t_rust - 2.5);
        let r = build_report(&ctx, &run_of(t));
        let o = get(&r, "frame_overlap.invoke.synthetic");
        // The passes cover the whole timeline: the whole 3 ms span.
        assert!((o.stats.as_ref().unwrap().p50 - 3.0).abs() < 1e-9);
        let a = get(&r, "acquire_overlap.invoke.synthetic");
        assert!(a.stats.as_ref().unwrap().p50 > 2.0);
        assert!(get(&r, "outside_frame.invoke.synthetic").value.abs() < 1e-9);
        assert_eq!(get(&r, "main_loop.invoke.acquire").value, 7.0);
        assert_eq!(get(&r, "main_loop.invoke.busy").value, 8.0);
        assert_eq!(get(&r, "main_loop.invoke.between").value, 0.0);
        assert!((get(&r, "refresh_hz_estimate.invoke").value - 125.0).abs() < 1e-9);
        assert!(get(&r, "acquire_wait_share.invoke").value < 1.0);
        assert_eq!(get(&r, "frames_skipped.invoke.occluded").value, 1.0);
        assert_eq!(get(&r, "frames_drawn.invoke").value, 125.0);
        assert_eq!(get(&r, "handler_ms.invoke").value, 0.07);
        assert_eq!(get(&r, "generator_lag.invoke").value, 12.0);
        assert_eq!(get(&r, "generator_burst.invoke").value, 16.0);
        assert_eq!(get(&r, "page_hidden_ms.invoke").value, 0.0);
        assert_eq!(get(&r, "generator_dropped.invoke").value, 0.0);
        assert_eq!(get(&r, "restarts.invoke").value, 0.0);
        assert!(!r.notes.iter().any(|n| n.contains("measured on attempt")));
        // One skipped pass in 126 is under the warning share.
        assert!(!r.notes.iter().any(|n| n.starts_with("WARNING")));
        let w = get(&r, "process_wait.invoke.synthetic");
        assert_eq!(w.stats.as_ref().unwrap().count, 1);
        assert!((w.value - 2.5).abs() < 1e-9);
        assert_eq!(
            get(&r, "frame_overlap.invoke.synthetic").verdict,
            Verdict::NoBudget
        );
        assert_eq!(r.params["present_mode"], "Fifo");
        assert_eq!(r.params["surface_thread"], "on");
        assert!(r.notes.iter().any(|n| n.starts_with("Diagnostics (#50)")));
        // Clock error can make an estimate negative: a zero-length span, never
        // a negative remainder.
        let mut t = transport(-0.5, 0.1, 0.005, 10);
        t.frames.push(FrameSpan {
            start: 0.0,
            end: 1_000.0,
            ..FrameSpan::default()
        });
        let neg = build_report(&ctx, &run_of(t));
        assert_eq!(
            get(&neg, "outside_frame.invoke.synthetic")
                .stats
                .as_ref()
                .unwrap()
                .min,
            0.0
        );
        assert_eq!(get(&neg, "frame_overlap.invoke.synthetic").value, 0.0);
        // Without passes there are no pass diagnostics.
        let plain = build_report(&ctx, &run_of(transport(3.0, 0.1, 0.005, 10)));
        assert!(
            !plain
                .measurements
                .iter()
                .any(|m| m.id.starts_with("frame_overlap."))
        );
    }

    #[test]
    fn suite_points_at_the_shell() {
        let ctx = Context::new("test").unwrap();
        let e = Input.run(&ctx).unwrap_err().to_string();
        assert!(e.contains("atlas-app --bench input"), "{e}");
    }
}
