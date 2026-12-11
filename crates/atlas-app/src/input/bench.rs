//! `atlas-app --bench input`: collects each transport's results from the
//! page and writes `<label>-input.json` with the `atlas-bench` report types.
//! The verdicts and the clock arithmetic live in
//! `atlas_bench::suites::input`, where they are unit-tested.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use atlas_bench::suites::input::{
    Arrival, ClockSample, EventKind, FrameSpan, InputRun, Source, TransportRun, build_report,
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

/// Most passes a [`FrameLog`] keeps between takes; later ones are dropped,
/// so a run that spins without vsync stays bounded (about 64 MB).
pub const MAX_FRAME_SPANS: usize = 1_000_000;

/// The render loop's passes and the present mode, kept while `--bench
/// input` runs (#50). The shell records; the bench takes them per transport.
#[derive(Default)]
pub struct FrameLog {
    spans: Mutex<Option<Vec<FrameSpan>>>,
    present_mode: Mutex<Option<String>>,
    /// Frames drawn since the window was last reported occluded (#50).
    drawn_in_a_row: AtomicU64,
    /// Passes the system could not show (occluded, minimised, timed out)
    /// since the current measurement began (#50).
    unseen_since_begin: AtomicU64,
    /// Whether the swap-chain thread ran (`on`, `off: <why>`, `lost: ...`).
    surface_thread: Mutex<Option<String>>,
}

/// Frames the window must draw in a row, with none occluded, before a
/// transport's measurement may start (#50): about 0.1 s at 120 Hz.
pub const READY_FRAMES: u64 = 12;

/// Longest wait for the window and page to be visible before a transport's
/// measurement; then the bench stops without a report (#50).
pub const READY_TIMEOUT_MS: u64 = 20_000;

impl FrameLog {
    /// Starts keeping passes.
    pub fn start(&self) {
        *lock(&self.spans) = Some(Vec::new());
    }

    /// Whether passes are being kept.
    #[must_use]
    pub fn active(&self) -> bool {
        lock(&self.spans).is_some()
    }

    pub fn record(&self, span: FrameSpan) {
        if let Some(v) = lock(&self.spans).as_mut()
            && v.len() < MAX_FRAME_SPANS
        {
            v.push(span);
        }
    }

    /// The passes since the last take; keeping continues.
    pub fn take(&self) -> Vec<FrameSpan> {
        lock(&self.spans)
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Records one render pass's outcome. For [`FrameLog::window_ready`] a
    /// drawn frame counts and a skip that means the window may not be seen
    /// (`hidden`: occluded or minimised; `timed_out`) starts over; other
    /// skips (a resize) leave the count as it is. Only `hidden` disturbs a
    /// running measurement ([`FrameLog::measurement_clean`]): a time-out can
    /// come from a busy machine with the window in front.
    pub fn note_frame(&self, drawn: bool, hidden: bool, timed_out: bool) {
        if hidden {
            self.unseen_since_begin.fetch_add(1, Ordering::Relaxed);
        }
        if hidden || timed_out {
            self.drawn_in_a_row.store(0, Ordering::Relaxed);
        } else if drawn {
            self.drawn_in_a_row.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Starts the readiness count again (each transport's page load), so a
    /// transport never starts on frames drawn before it.
    pub fn reset_ready(&self) {
        self.drawn_in_a_row.store(0, Ordering::Relaxed);
    }

    /// A measurement begins: forget earlier unseen passes.
    pub fn begin_measurement(&self) {
        self.unseen_since_begin.store(0, Ordering::Relaxed);
    }

    /// No pass since the measurement began was one the system could not
    /// show (#50): the window stayed visible.
    #[must_use]
    pub fn measurement_clean(&self) -> bool {
        self.unseen_since_begin.load(Ordering::Relaxed) == 0
    }

    /// The window is visible to the system: it drew [`READY_FRAMES`] frames
    /// in a row without being reported occluded.
    #[must_use]
    pub fn window_ready(&self) -> bool {
        self.drawn_in_a_row.load(Ordering::Relaxed) >= READY_FRAMES
    }

    /// Records whether the swap-chain thread runs (decision 0025).
    pub fn set_surface_thread(&self, state: String) {
        *lock(&self.surface_thread) = Some(state);
    }

    #[must_use]
    pub fn surface_thread(&self) -> Option<String> {
        lock(&self.surface_thread).clone()
    }

    pub fn set_present_mode(&self, mode: Option<String>) {
        *lock(&self.present_mode) = mode;
    }

    #[must_use]
    pub fn present_mode(&self) -> Option<String> {
        lock(&self.present_mode).clone()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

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
    /// Synthetic generator ticks, `[lag_ms, events]` (#50). Absent from an
    /// older page.
    #[serde(default)]
    pub generator: Vec<[f64; 2]>,
    /// Time the page was hidden while this transport ran, ms.
    #[serde(default)]
    pub hidden_ms: Option<f64>,
    /// Slots the generator dropped instead of catching up (`--no-catch-up`).
    #[serde(default)]
    pub dropped_slots: u64,
    /// Measurement attempts discarded because the window was hidden or
    /// covered during them (#50).
    #[serde(default)]
    pub restarts: u32,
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
    pub frame_log: Arc<FrameLog>,
    /// `--input-present-mode` as given.
    pub input_present_mode: &'static str,
    /// Non-default options of this run (#50); empty for a gate run.
    pub diagnostic: Vec<String>,
    /// Synthetic events per second.
    pub rate_hz: u32,
    /// Diagnostic pacing without catch-up bursts (#50).
    pub no_catch_up: bool,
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
            frame_log: Arc::default(),
            input_present_mode: "vsync",
            diagnostic: Vec::new(),
            rate_hz: SYNTHETIC_RATE_HZ,
            no_catch_up: false,
            started: Instant::now(),
            parts: Vec::new(),
        }
    }

    /// Takes the render loop's passes from `log` (#50).
    #[must_use]
    pub fn with_frame_log(mut self, log: Arc<FrameLog>) -> Self {
        self.frame_log = log;
        self
    }

    /// Records the run's options. Any non-default one makes it a diagnostic
    /// run: marked in the report, written beside the gate run's file, and
    /// ignored by the gate (#50).
    #[must_use]
    pub fn with_run_mode(
        mut self,
        input_present_mode: &'static str,
        diagnostic: Vec<String>,
    ) -> Self {
        self.input_present_mode = input_present_mode;
        self.diagnostic = diagnostic;
        self
    }

    /// Sets the synthetic generator's rate and pacing (#50).
    #[must_use]
    pub fn with_pacing(mut self, rate_hz: u32, no_catch_up: bool) -> Self {
        self.rate_hz = rate_hz.max(1);
        self.no_catch_up = no_catch_up;
        self
    }

    /// The `bench` part of the `input_config` reply.
    #[must_use]
    pub fn page_config(&self, index: usize, count: usize) -> Value {
        json!({
            "index": index,
            "count": count,
            "realSecs": self.real_secs,
            "syntheticPerKind": self.synthetic_per_kind,
            "rateHz": self.rate_hz,
            "noCatchUp": self.no_catch_up,
            "readyTimeoutMs": READY_TIMEOUT_MS,
        })
    }

    /// Records one transport: the page's numbers plus the events the queue
    /// logged that claim this transport.
    pub fn add_part(
        &mut self,
        id: TransportId,
        part: BenchPart,
        log: &[Stamped],
        handler_ms: Vec<f64>,
    ) {
        let mut run = transport_run(id, part, log);
        run.frames = self.frame_log.take();
        run.handler_ms = handler_ms;
        self.parts.push(run);
    }

    /// Writes the report and prints one line per measurement.
    pub fn finish(&mut self) -> Result<()> {
        let run = InputRun {
            transports: std::mem::take(&mut self.parts),
            buildings: self.buildings,
            layering: self.layering.to_owned(),
            synthetic_per_kind: self.synthetic_per_kind,
            synthetic_rate_hz: self.rate_hz,
            frames_drawn: self.frames.load(Ordering::Relaxed),
            run_secs: self.started.elapsed().as_secs_f64(),
            present_mode: self.frame_log.present_mode(),
            surface_thread: self.frame_log.surface_thread(),
            input_present_mode: self.input_present_mode.to_owned(),
            diagnostic: self.diagnostic.clone(),
        };
        let report = build_report(&self.ctx, &run);
        let variant = (!self.diagnostic.is_empty()).then(|| self.diagnostic.join("-"));
        let path = report.write_variant(&self.out, variant.as_deref())?;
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
        if !self.diagnostic.is_empty() {
            println!(
                "DIAGNOSTIC RUN ({}): not a gate run; the gate ignores this report",
                self.diagnostic.join(", ")
            );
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
                t_arrive: s.t_arrive,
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
        frames: Vec::new(),
        handler_ms: Vec::new(),
        generator_ticks: part
            .generator
            .iter()
            .filter(|[lag, n]| lag.is_finite() && n.is_finite() && *n >= 0.0)
            .map(|&[lag, n]| (lag, n as u32))
            .collect(),
        page_hidden_ms: part.hidden_ms,
        generator_dropped: part.dropped_slots,
        restarts: part.restarts,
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
            "realSecs": 20.0,
            "generator": [[0.5, 4.0], [3.0, 7.0]],
            "hiddenMs": 12.5,
            "restarts": 2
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
                t_arrive: None,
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
        assert_eq!(t.generator_ticks, vec![(0.5, 4), (3.0, 7)]);
        assert_eq!(t.page_hidden_ms, Some(12.5));
        assert_eq!(t.restarts, 2);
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
        b.frame_log.start();
        b.frame_log.set_present_mode(Some("Fifo".into()));
        b.frame_log.set_surface_thread("on".into());
        b.frame_log.record(FrameSpan {
            start: 1.0,
            end: 2.0,
            ..FrameSpan::default()
        });
        let part: BenchPart = serde_json::from_value(json!({
            "transport": "invoke", "timerStepMs": 1.0, "crossOriginIsolated": false,
            "clock": [[0.0, 10.0, 1.0]], "rtt": [], "sent": [], "realSecs": 0.0
        }))
        .unwrap();
        b.add_part(TransportId::Invoke, part, &[], vec![0.1]);
        b.finish().unwrap();
        let text = std::fs::read_to_string(dir.join("test-input.json")).unwrap();
        let r: atlas_bench::Report = serde_json::from_str(&text).unwrap();
        assert_eq!(r.suite, "input");
        assert_eq!(r.params["frames_drawn"], 3);
        assert_eq!(r.params["present_mode"], "Fifo");
        assert_eq!(r.params["surface_thread"], "on");
        assert!(
            r.measurements
                .iter()
                .any(|m| m.id == "main_loop.invoke.busy")
        );
        assert!(b.frame_log.take().is_empty(), "the part took the passes");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_window_is_ready_after_frames_drawn_in_a_row() {
        let log = FrameLog::default();
        assert!(!log.window_ready(), "nothing drawn yet");
        for _ in 0..READY_FRAMES - 1 {
            log.note_frame(true, false, false);
        }
        assert!(!log.window_ready());
        // A skip for another reason (a resize) neither counts nor resets.
        log.note_frame(false, false, false);
        assert!(!log.window_ready());
        log.note_frame(true, false, false);
        assert!(log.window_ready());
        // Occluded, minimised or timed out: start over.
        log.note_frame(false, true, false);
        assert!(!log.window_ready());
        for _ in 0..READY_FRAMES {
            log.note_frame(true, false, false);
        }
        log.note_frame(false, false, true);
        assert!(!log.window_ready(), "a time-out starts the count over too");
        for _ in 0..READY_FRAMES {
            log.note_frame(true, false, false);
        }
        assert!(log.window_ready());
        // A new transport's page load: frames from before do not count.
        log.reset_ready();
        assert!(!log.window_ready());
    }

    #[test]
    fn a_measurement_is_clean_until_a_pass_cannot_be_shown() {
        let log = FrameLog::default();
        log.begin_measurement();
        assert!(log.measurement_clean());
        log.note_frame(true, false, false);
        log.note_frame(false, false, false);
        assert!(log.measurement_clean(), "drawn and resize skips are fine");
        log.note_frame(false, false, true);
        assert!(
            log.measurement_clean(),
            "a time-out alone does not disturb it"
        );
        log.note_frame(false, true, false);
        assert!(!log.measurement_clean(), "covered or minimised: disturbed");
        log.begin_measurement();
        assert!(log.measurement_clean(), "a new attempt starts clean");
    }

    #[test]
    fn frame_log_is_bounded_and_off_until_started() {
        let log = FrameLog::default();
        log.record(FrameSpan::default());
        assert!(!log.active());
        assert!(log.take().is_empty());
        log.start();
        for _ in 0..MAX_FRAME_SPANS + 5 {
            log.record(FrameSpan::default());
        }
        assert_eq!(log.take().len(), MAX_FRAME_SPANS);
        log.record(FrameSpan::default());
        assert_eq!(log.take().len(), 1, "taking makes room again");
    }

    /// A diagnostic run never overwrites the gate run's file and says what
    /// it is (#50).
    #[test]
    fn diagnostic_run_is_written_beside_the_gate_run() {
        let dir = std::env::temp_dir().join(format!("atlas-app-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut b = Bench::new(
            Context::new("test").unwrap(),
            dir.clone(),
            0,
            10,
            1_000,
            "child",
            Arc::new(AtomicU64::new(3)),
        )
        .with_run_mode("no-vsync", vec!["no-vsync".into()]);
        let part: BenchPart = serde_json::from_value(json!({
            "transport": "invoke", "timerStepMs": 1.0, "crossOriginIsolated": false,
            "clock": [[0.0, 10.0, 1.0]], "rtt": [], "sent": [], "realSecs": 0.0
        }))
        .unwrap();
        b.add_part(TransportId::Invoke, part, &[], vec![0.1]);
        b.finish().unwrap();
        assert!(!dir.join("test-input.json").exists());
        let text = std::fs::read_to_string(dir.join("test-input-no-vsync.json")).unwrap();
        let r: atlas_bench::Report = serde_json::from_str(&text).unwrap();
        assert!(atlas_bench::suites::input::is_diagnostic(&r));
        assert_eq!(r.params["input_present_mode"], "no-vsync");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
