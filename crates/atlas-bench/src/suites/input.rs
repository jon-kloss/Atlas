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
    r.notes.push(
        "error = max half round trip of the clock-offset estimates + 2 x observed page timer \
         step + unexplained drift between offset windows."
            .into(),
    );
    r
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
    fn suite_points_at_the_shell() {
        let ctx = Context::new("test").unwrap();
        let e = Input.run(&ctx).unwrap_err().to_string();
        assert!(e.contains("atlas-app --bench input"), "{e}");
    }
}
