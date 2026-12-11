//! `atlas-app --bench input`: collects each transport's results from the
//! page and writes `<label>-input.json` with the `atlas-bench` report types.
//! The verdicts and the clock arithmetic live in
//! `atlas_bench::suites::input`, where they are unit-tested.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::Result;
use atlas_bench::suites::input::{
    Arrival, ClockSample, EventKind, InputRun, Source, TransportRun, build_report,
};
use atlas_bench::{Context, Verdict};
use serde::Deserialize;
use serde_json::{Value, json};

use super::message::TransportId;
use super::queue::Stamped;

/// Synthetic events per kind (decision 0006: at least 10,000).
pub const SYNTHETIC_PER_KIND: u32 = 10_000;
/// Synthetic dispatch rate, events per second across all kinds.
pub const SYNTHETIC_RATE_HZ: u32 = 1_000;
/// Default real-input period per transport, seconds.
pub const REAL_SECS: u32 = 20;
/// Default city in bench mode (#12: measure while the 1,000,000-building
/// city renders).
pub const BENCH_BUILDINGS: u32 = 1_000_000;

/// One group of page-side numbers.
#[derive(Clone, Debug, Deserialize)]
pub struct Group<T> {
    pub kind: EventKind,
    pub source: Source,
    pub values: T,
}

/// What the page sends at the end of one transport.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchPart {
    pub transport: String,
    /// `null` when the page saw no tick: unknown, so no verdict.
    pub timer_step_ms: Option<f64>,
    pub cross_origin_isolated: bool,
    /// `[t0, t_rust, t3]` per clock round trip, ms.
    pub clock: Vec<[f64; 3]>,
    /// Handler start to reply, ms, per event.
    pub rtt: Vec<Group<Vec<f64>>>,
    pub sent: Vec<Group<u64>>,
    pub real_secs: f64,
}

/// Bench settings and the parts collected so far.
pub struct Bench {
    pub ctx: Context,
    pub out: PathBuf,
    pub real_secs: u32,
    pub synthetic_per_kind: u32,
    pub buildings: u32,
    pub layering: &'static str,
    pub frames: Arc<AtomicU64>,
    started: Instant,
    parts: Vec<TransportRun>,
}

impl Bench {
    #[must_use]
    pub fn new(
        ctx: Context,
        out: PathBuf,
        real_secs: u32,
        synthetic_per_kind: u32,
        buildings: u32,
        layering: &'static str,
        frames: Arc<AtomicU64>,
    ) -> Self {
        Self {
            ctx,
            out,
            real_secs,
            synthetic_per_kind,
            buildings,
            layering,
            frames,
            started: Instant::now(),
            parts: Vec::new(),
        }
    }

    /// The `bench` part of the `input_config` reply.
    #[must_use]
    pub fn page_config(&self, index: usize, count: usize) -> Value {
        json!({
            "index": index,
            "count": count,
            "realSecs": self.real_secs,
            "syntheticPerKind": self.synthetic_per_kind,
            "rateHz": SYNTHETIC_RATE_HZ,
        })
    }

    /// Records one transport: the page's numbers plus the events the queue
    /// logged that claim this transport.
    pub fn add_part(&mut self, id: TransportId, part: BenchPart, log: &[Stamped]) {
        self.parts.push(transport_run(id, part, log));
    }

    /// Writes the report and prints one line per measurement.
    pub fn finish(&mut self) -> Result<()> {
        let run = InputRun {
            transports: std::mem::take(&mut self.parts),
            buildings: self.buildings,
            layering: self.layering.to_owned(),
            synthetic_per_kind: self.synthetic_per_kind,
            synthetic_rate_hz: SYNTHETIC_RATE_HZ,
            frames_drawn: self.frames.load(Ordering::Relaxed),
            run_secs: self.started.elapsed().as_secs_f64(),
        };
        let report = build_report(&self.ctx, &run);
        let path = report.write(&self.out)?;
        for m in &report.measurements {
            let shown = ["latency.", "lost.", "rtt_half.", "error."];
            if !shown.iter().any(|p| m.id.starts_with(p)) {
                continue;
            }
            let tag = match m.verdict {
                Verdict::Pass => "PASS",
                Verdict::Fail => "FAIL",
                Verdict::NoBudget => "----",
                Verdict::Inconclusive => "INCONCLUSIVE",
            };
            match m.error {
                Some(e) => println!("{tag} {} = {:.3} ± {e:.3} {}", m.id, m.value, m.unit),
                None => println!("{tag} {} = {:.3} {}", m.id, m.value, m.unit),
            }
        }
        println!("wrote {}", path.display());
        Ok(())
    }
}

/// Pure: the page's part and the queue log as one [`TransportRun`].
#[must_use]
pub fn transport_run(id: TransportId, part: BenchPart, log: &[Stamped]) -> TransportRun {
    let mine = log.iter().filter(|s| s.msg.transport == id);
    let mut paths = BTreeMap::new();
    let arrivals = mine
        .map(|s| {
            *paths.entry(s.path.as_str().to_owned()).or_insert(0) += 1;
            Arrival {
                kind: s.msg.kind.event_kind(),
                source: s.msg.source(),
                t_js: s.msg.t_js,
                t_rust: s.t_rust,
                on_main_thread: s.on_main_thread,
            }
        })
        .collect();
    let mut sent = BTreeMap::new();
    for g in &part.sent {
        *sent.entry((g.kind, g.source)).or_insert(0) += g.values;
    }
    TransportRun {
        transport: id.as_str().to_owned(),
        arrivals,
        clock: part
            .clock
            .iter()
            .map(|&[t0, t_rust, t3]| ClockSample { t0, t_rust, t3 })
            .collect(),
        timer_step_ms: part.timer_step_ms.unwrap_or(f64::NAN),
        cross_origin_isolated: part.cross_origin_isolated,
        rtt_ms: part
            .rtt
            .iter()
            .flat_map(|g| g.values.iter().map(move |&v| (g.kind, g.source, v)))
            .collect(),
        sent,
        paths,
        real_secs: part.real_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::message::{Kind, SYNTHETIC, sample};
    use crate::input::queue::Path;

    #[test]
    fn part_from_page_json_and_log() {
        let part: BenchPart = serde_json::from_value(json!({
            "transport": "invoke",
            "timerStepMs": 0.1,
            "crossOriginIsolated": true,
            "clock": [[1.0, 101.5, 2.0]],
            "rtt": [{"kind": "wheel", "source": "synthetic", "values": [0.5, 0.7]}],
            "sent": [
                {"kind": "wheel", "source": "synthetic", "values": 2},
                {"kind": "key", "source": "real", "values": 1}
            ],
            "realSecs": 20.0
        }))
        .unwrap();
        let stamp = |kind, flags, transport, path| {
            let mut msg = sample(kind, 0);
            msg.flags = flags;
            msg.transport = transport;
            msg.t_js = 5.0;
            Stamped {
                msg,
                path,
                t_rust: 106.0,
                on_main_thread: true,
            }
        };
        let log = [
            stamp(Kind::Wheel, SYNTHETIC, TransportId::Invoke, Path::Fetch),
            stamp(
                Kind::Wheel,
                SYNTHETIC,
                TransportId::Invoke,
                Path::PostMessage,
            ),
            stamp(Kind::KeyUp, 0, TransportId::Invoke, Path::Fetch),
            // Another transport's late event is not counted here.
            stamp(Kind::KeyUp, 0, TransportId::WebSocket, Path::WebSocket),
        ];
        let t = transport_run(TransportId::Invoke, part, &log);
        assert_eq!(t.transport, "invoke");
        assert_eq!(t.arrivals.len(), 3);
        assert_eq!(t.paths["fetch"], 2);
        assert_eq!(t.paths["post-message"], 1);
        assert_eq!(t.sent[&(EventKind::Wheel, Source::Synthetic)], 2);
        assert_eq!(t.sent[&(EventKind::Key, Source::Real)], 1);
        assert_eq!(t.rtt_ms.len(), 2);
        assert_eq!(t.arrivals[2].kind, EventKind::Key);
        assert_eq!(t.arrivals[2].source, Source::Real);
        assert_eq!(t.clock[0].t_rust, 101.5);
        assert!(t.cross_origin_isolated);
    }

    #[test]
    fn finish_writes_the_report() {
        let dir = std::env::temp_dir().join(format!("atlas-app-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut b = Bench::new(
            Context::new("test").unwrap(),
            dir.clone(),
            0,
            10,
            1_000,
            "child",
            Arc::new(AtomicU64::new(3)),
        );
        let part: BenchPart = serde_json::from_value(json!({
            "transport": "invoke", "timerStepMs": 1.0, "crossOriginIsolated": false,
            "clock": [[0.0, 10.0, 1.0]], "rtt": [], "sent": [], "realSecs": 0.0
        }))
        .unwrap();
        b.add_part(TransportId::Invoke, part, &[]);
        b.finish().unwrap();
        let text = std::fs::read_to_string(dir.join("test-input.json")).unwrap();
        let r: atlas_bench::Report = serde_json::from_str(&text).unwrap();
        assert_eq!(r.suite, "input");
        assert_eq!(r.params["frames_drawn"], 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
