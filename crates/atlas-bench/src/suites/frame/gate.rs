//! What a frame run measured, and the report and CSV built from it. Pure and
//! GPU-free, so every verdict rule is unit-tested.
//!
//! Verdicts follow decision 0002: over the scripted path, vsync off, on a
//! 2560 by 1440 physical-pixel surface, pass when the 99th-percentile frame
//! time is at most 16.6 ms and no frame exceeds 33.3 ms. The two frame-time
//! budgets are applied only under gate conditions (below); a run with vsync
//! still on is always marked `fail`, never `pass`.

use std::fmt::Write as _;

use crate::{Budget, Comparison, Context, GpuInfo, Measurement, Report, Stats, Verdict};

/// Decision 0002: 99th-percentile frame time limit, ms.
pub const P99_LIMIT_MS: f64 = 16.6;
/// Decision 0002: no frame above this, ms.
pub const MAX_LIMIT_MS: f64 = 33.3;
/// SDD 19 and decision 0004: building instances (buildings plus merged blocks).
pub const INSTANCE_CAP: f64 = 4_000.0;
/// SDD 19: draw calls per frame.
pub const DRAW_CALL_CAP: f64 = 200.0;
/// SDD 23.1: buildings in the gate city.
pub const GATE_BUILDINGS: u32 = 1_000_000;
/// Decision 0002: physical surface size of the gate run.
pub const GATE_SIZE: (u32, u32) = (2560, 1440);

/// Which runs to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameMode {
    Window,
    Offscreen,
    Both,
}

impl FrameMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Offscreen => "offscreen",
            Self::Both => "both",
        }
    }
    pub fn window(self) -> bool {
        matches!(self, Self::Window | Self::Both)
    }
    pub fn offscreen(self) -> bool {
        matches!(self, Self::Offscreen | Self::Both)
    }
}

/// Adapter facts, as plain values.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub device_type: String,
    pub backend: String,
    pub driver: String,
    pub driver_info: String,
}

/// Microsoft's WARP software rasteriser on DX12.
const WARP_VENDOR: u32 = 0x1414;
const WARP_DEVICE: u32 = 0x8c;

impl Adapter {
    /// A CPU (software) adapter such as Mesa lavapipe, llvmpipe or WARP.
    /// Its timings are never gate numbers.
    pub fn is_software(&self) -> bool {
        self.device_type == "Cpu" || (self.vendor == WARP_VENDOR && self.device == WARP_DEVICE)
    }
}

/// Per-frame samples of one measured pass over the path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Samples {
    /// Start of selection for frame n to start of selection for frame n + 1.
    pub frame_ms: Vec<f64>,
    pub select_ms: Vec<f64>,
    /// Map pass GPU time per frame, when timestamp queries were in use.
    pub gpu_pass_ms: Vec<Option<f64>>,
    pub instances: Vec<u32>,
    pub draw_calls: Vec<u32>,
    /// What the M1 features did (#118).
    pub extra: Extra,
}

/// SDD 19 and decision 0004 caps, as the suite asserts them per frame.
pub const LABEL_CAP: u32 = 60;
/// SDD 6.3, 19: ribbons per frame (#437).
pub const RIBBON_CAP: u32 = 150;
/// SDD 18.5, 19: label placement per frame, ms.
pub const LABEL_PLACE_LIMIT_MS: f64 = 0.5;

/// Per-frame counters of the M1 features over one measured pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// Label placement time per frame, ms (0 with labels off).
    pub label_ms: Vec<f64>,
    /// Labels drawn per frame (placed and fading out).
    pub labels: Vec<u32>,
    /// Text draw calls per frame.
    pub text_draws: Vec<u32>,
    /// Post-pass draw calls per frame (tone map and bloom).
    pub post_draws: Vec<u32>,
    /// Bloom draw calls per frame.
    pub bloom_draws: Vec<u32>,
    /// Pick draw calls per frame.
    pub pick_draws: Vec<u32>,
    /// Ribbons drawn per frame (#437).
    pub ribbons: Vec<u32>,
    /// Ribbon pass draw calls per frame.
    pub ribbon_draws: Vec<u32>,
    /// Cross-fades running per frame.
    pub fades: Vec<u32>,
    /// Cross-fades that started, over the pass.
    pub fades_started: u64,
    /// Changes of level that cut instead of fading because both forms did
    /// not fit under the caps, over the pass.
    pub popped: u64,
    /// Pick requests made and answered, over the pass.
    pub picks_asked: u64,
    pub picks_answered: u64,
    /// Picks the renderer drew (pick pass and read-back submitted), over
    /// the pass.
    pub picks_drawn: u64,
    /// What the quality governor would have done, run observe-only.
    pub governor: GovernorTrace,
    /// Frames that broke a cap (instances, draw calls, labels, ribbons),
    /// over the pass, and the first few described.
    pub violations: u64,
    pub violation_examples: Vec<String>,
}

/// An observe-only governor's decisions over a pass: it was fed the frame
/// times and nothing changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GovernorTrace {
    pub steps_down: u32,
    pub steps_up: u32,
    /// Lowest rung it would have reached, `None` when it never fed.
    pub lowest: Option<String>,
    pub proposed_low_power: bool,
    /// Steps of the ribbon detail, down or up (#437), and the lowest
    /// reached, `None` when it never stepped.
    pub ribbon_steps: u32,
    pub lowest_ribbons: Option<String>,
}

/// Facts about what a mode's renderer was set up as.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    /// `off`, `half` or `full`, as drawn.
    pub bloom: String,
    /// The theme drawn in.
    pub theme: String,
    /// The renderer's governor rung before and after the run: the run feeds
    /// it nothing, so both must be `full` or the run is not valid.
    pub rung_start: String,
    pub rung_end: String,
    /// Why low-power mode would be proposed for this adapter; the run never
    /// enters it either way.
    pub low_power_detected: Option<String>,
    /// Bytes of instance arrays on the GPU.
    pub gpu_instance_bytes: u64,
}

/// How a mode's run ended.
#[derive(Clone, Debug, PartialEq)]
// One value per mode run, held briefly: the size difference costs nothing.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Measured(Samples),
    /// Not measured, with the reason (window occluded, wrong size, ...).
    Aborted(String),
}

/// One mode's run.
#[derive(Clone, Debug, PartialEq)]
pub struct ModeRun {
    /// `None` when no renderer could be started.
    pub adapter: Option<Adapter>,
    /// The present mode in force (window only), as wgpu names it.
    pub present_mode: Option<String>,
    /// Verified surface size in physical pixels.
    pub surface: Option<(u32, u32)>,
    /// The window had to be made borderless to get the size.
    pub borderless: bool,
    /// Timestamp queries were available and used.
    pub timestamps: bool,
    /// Quality in force, caps and target memory (#228).
    pub render: Option<crate::RenderInfo>,
    /// Facts about this run for the report notes.
    pub notes: Vec<String>,
    /// What the renderer was set up as (#118).
    pub facts: Option<Facts>,
    /// The second pass over the path in the 2D map, when asked for and
    /// measured.
    pub two_d: Option<Samples>,
    pub outcome: Outcome,
}

impl ModeRun {
    pub fn aborted(reason: impl Into<String>) -> Self {
        Self {
            adapter: None,
            present_mode: None,
            surface: None,
            borderless: false,
            timestamps: false,
            render: None,
            notes: Vec::new(),
            facts: None,
            two_d: None,
            outcome: Outcome::Aborted(reason.into()),
        }
    }

    fn samples(&self) -> Option<&Samples> {
        match &self.outcome {
            Outcome::Measured(s) => Some(s),
            Outcome::Aborted(_) => None,
        }
    }
}

/// Everything a frame run produced.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRun {
    pub buildings: u32,
    pub seed: u64,
    pub size: (u32, u32),
    pub mode: FrameMode,
    pub frames: u32,
    pub extent: (u32, u32),
    pub path_hash: u64,
    /// Generator parameters as (name, value), decision 0008.
    pub synthetic: Vec<(String, String)>,
    pub city_generate_s: f64,
    pub scene_build_s: f64,
    pub instance_bytes: u64,
    /// The feature set the workload had on (#118).
    pub features: super::features::FeatureSet,
    /// Variant name when this run is an ablation (`no-bloom`...), `None` for
    /// the run the command line asked for.
    pub ablation: Option<String>,
    pub window: Option<ModeRun>,
    pub offscreen: Option<ModeRun>,
}

/// Vsync could not be turned off.
pub fn is_vsync(present_mode: &str) -> bool {
    matches!(present_mode, "Fifo" | "FifoRelaxed")
}

/// Why the windowed frame-time budgets do not apply to this run; empty when
/// they do.
pub fn gate_blockers(run: &FrameRun, window: &ModeRun) -> Vec<String> {
    let mut why = Vec::new();
    if run.buildings != GATE_BUILDINGS {
        why.push(format!(
            "{} buildings; the gate needs {GATE_BUILDINGS}",
            run.buildings
        ));
    }
    let default_seed = atlas_layout::SyntheticParams::default().seed;
    if run.seed != default_seed {
        why.push(format!(
            "seed {:#018x}; the gate city uses the default seed {default_seed:#018x}",
            run.seed
        ));
    }
    match window.present_mode.as_deref() {
        None | Some("unknown") => why.push("present mode unknown".into()),
        Some(_) => {}
    }
    if run.frames != atlas_scene::DEFAULT_FRAMES {
        why.push(format!(
            "{} frames; the gate needs the full path of {}",
            run.frames,
            atlas_scene::DEFAULT_FRAMES
        ));
    }
    if window.surface != Some(GATE_SIZE) {
        let got = window
            .surface
            .map_or_else(|| "unknown".to_string(), |(w, h)| format!("{w}x{h}"));
        why.push(format!(
            "surface {got} physical pixels; the gate needs {}x{}",
            GATE_SIZE.0, GATE_SIZE.1
        ));
    }
    match &window.adapter {
        Some(a) if a.is_software() => {
            why.push(format!(
                "software adapter ({}); its timings are never gate numbers",
                a.name
            ));
        }
        Some(_) => {}
        None => why.push("adapter unknown".into()),
    }
    why
}

fn stats_of(values: &[f64]) -> Option<Stats> {
    Stats::from_samples(&mut values.to_vec())
}

fn budget(limit: f64, source: &str) -> Budget {
    Budget {
        limit,
        comparison: Comparison::Le,
        source: source.into(),
    }
}

/// The two windowed frame-time measurements with their verdicts.
pub fn window_measurements(
    samples: &[f64],
    present_mode: &str,
    gate: bool,
) -> Option<[Measurement; 2]> {
    window_rows(samples, present_mode, gate, "")
}

/// [`window_measurements`] with `suffix` on both ids (`.2d`).
pub fn window_rows(
    samples: &[f64],
    present_mode: &str,
    gate: bool,
    suffix: &str,
) -> Option<[Measurement; 2]> {
    let st = stats_of(samples)?;
    let source = "decision 0002";
    let (p99_budget, max_budget) = if gate || is_vsync(present_mode) {
        (
            Some(budget(P99_LIMIT_MS, source)),
            Some(budget(MAX_LIMIT_MS, source)),
        )
    } else {
        (None, None)
    };
    let mut p99 = Measurement::new(
        &format!("frame_ms.window{suffix}"),
        "ms",
        st.p99,
        p99_budget,
        Some(st.clone()),
    );
    let mut max = Measurement::new(
        &format!("frame_ms.window{suffix}.max"),
        "ms",
        st.max,
        max_budget,
        None,
    );
    if is_vsync(present_mode) {
        p99.verdict = Verdict::Fail;
        max.verdict = Verdict::Fail;
    }
    Some([p99, max])
}

fn adapter_gpu_info(a: &Adapter, present_mode: String, surface: (u32, u32)) -> GpuInfo {
    GpuInfo {
        name: a.name.clone(),
        vendor: a.vendor,
        device: a.device,
        device_type: a.device_type.clone(),
        backend: a.backend.clone(),
        driver: a.driver.clone(),
        driver_info: a.driver_info.clone(),
        present_mode,
        surface_width: surface.0,
        surface_height: surface.1,
    }
}

/// The report for a finished run.
pub fn build_report(ctx: &Context, run: &FrameRun) -> Report {
    let mut r = ctx.new_report("frame");
    let window = run.window.as_ref();
    let offscreen = run.offscreen.as_ref();

    // GPU facts: the window run when it reached an adapter, else offscreen.
    let primary = window
        .filter(|w| w.adapter.is_some())
        .or(offscreen.filter(|o| o.adapter.is_some()));
    if let Some(p) = primary
        && let Some(a) = &p.adapter
    {
        let present = p
            .present_mode
            .clone()
            .unwrap_or_else(|| "none (offscreen)".into());
        r.gpu = Some(adapter_gpu_info(a, present, p.surface.unwrap_or(run.size)));
    }
    let software = primary
        .and_then(|p| p.adapter.as_ref())
        .is_some_and(Adapter::is_software);
    let offscreen_adapter = offscreen
        .and_then(|o| o.adapter.as_ref())
        .filter(|o| primary.and_then(|p| p.adapter.as_ref()) != Some(*o))
        .map(|o| format!("{} ({}, {})", o.name, o.backend, o.device_type));

    r.render = primary.and_then(|p| p.render.clone());
    if let (Some(w), Some(o)) = (
        window.and_then(|m| m.render.as_ref()),
        offscreen.and_then(|m| m.render.as_ref()),
    ) && (w.aa != o.aa || w.hdr != o.hdr)
    {
        r.notes.push(format!(
            "The window and offscreen runs drew at different quality: window {}, offscreen {}.",
            w.label(),
            o.label()
        ));
    }
    r.params = serde_json::json!({
        "buildings": run.buildings,
        "seed": format!("{:#018x}", run.seed),
        "size": format!("{}x{}", run.size.0, run.size.1),
        "mode": run.mode.name(),
        "frames": run.frames,
        "warmup": "one full pass of the path before the measured pass",
        "path_hash": format!("{:#018x}", run.path_hash),
        "city_extent": format!("{}x{}", run.extent.0, run.extent.1),
        "synthetic": run.synthetic.iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect::<serde_json::Map<_, _>>(),
        "software_adapter": software,
        "window_borderless": window.is_some_and(|w| w.borderless),
        "timestamp_query": offscreen.is_some_and(|o| o.timestamps),
        "offscreen_adapter": offscreen_adapter,
        "m1": m1_params(run, primary),
    });

    let m = |id: &str, unit: &str, v: f64| Measurement::new(id, unit, v, None, None);
    let mut out = Vec::new();

    for run in [window, offscreen].into_iter().flatten() {
        r.notes.extend(run.notes.iter().cloned());
    }
    if let Some(w) = window {
        match &w.outcome {
            Outcome::Measured(s) => {
                let present = w.present_mode.as_deref().unwrap_or("unknown");
                let blockers = gate_blockers(run, w);
                if let Some(ms) = window_measurements(&s.frame_ms, present, blockers.is_empty()) {
                    out.extend(ms);
                }
                if let Some(two_d) = &w.two_d
                    && let Some(ms) =
                        window_rows(&two_d.frame_ms, present, blockers.is_empty(), ".2d")
                {
                    out.extend(ms);
                }
                if is_vsync(present) {
                    r.notes.push(format!(
                        "NOT VALID: the window ran with present mode {present}, so vsync was on. \
                         Decision 0002 needs vsync off; the windowed verdicts are forced to fail."
                    ));
                } else if blockers.is_empty() {
                    r.notes.push(format!(
                        "Gate conditions met: decision 0002 budgets applied to the window \
                         (present mode {present})."
                    ));
                } else {
                    r.notes.push(format!(
                        "No gate verdict for the window: {}.",
                        blockers.join("; ")
                    ));
                }
            }
            Outcome::Aborted(why) => {
                r.notes.push(format!("Windowed run not measured: {why}"));
            }
        }
    }
    if let Some(o) = offscreen {
        match &o.outcome {
            Outcome::Measured(s) => {
                if let Some(st) = stats_of(&s.frame_ms) {
                    out.push(Measurement::new(
                        "frame_ms.offscreen",
                        "ms",
                        st.p99,
                        None,
                        Some(st),
                    ));
                }
                if let Some(st) = o.two_d.as_ref().and_then(|t| stats_of(&t.frame_ms)) {
                    out.push(Measurement::new(
                        "frame_ms.offscreen.2d",
                        "ms",
                        st.p99,
                        None,
                        Some(st),
                    ));
                }
                let gpu: Vec<f64> = s.gpu_pass_ms.iter().flatten().copied().collect();
                if let Some(st) = stats_of(&gpu) {
                    out.push(Measurement::new(
                        "gpu_pass_ms",
                        "ms",
                        st.p99,
                        None,
                        Some(st),
                    ));
                } else {
                    r.notes.push(if o.timestamps {
                        "GPU pass time: timestamp queries enabled but no value was read back."
                            .into()
                    } else {
                        "GPU pass time not recorded: the adapter lacks TIMESTAMP_QUERY.".into()
                    });
                }
            }
            Outcome::Aborted(why) => {
                r.notes.push(format!("Offscreen run not measured: {why}"));
            }
        }
    }

    let measured: Vec<&Samples> = [window, offscreen]
        .into_iter()
        .flatten()
        .filter_map(ModeRun::samples)
        .collect();
    if !measured.is_empty() {
        let max_of = |f: fn(&Samples) -> &Vec<u32>| {
            measured
                .iter()
                .flat_map(|s| f(s).iter())
                .copied()
                .max()
                .unwrap_or(0)
        };
        out.push(Measurement::new(
            "instances.max",
            "count",
            f64::from(max_of(|s| &s.instances)),
            Some(budget(INSTANCE_CAP, "SDD 19, decision 0004")),
            None,
        ));
        out.push(Measurement::new(
            "draw_calls.max",
            "count",
            f64::from(max_of(|s| &s.draw_calls)),
            Some(budget(DRAW_CALL_CAP, "SDD 19")),
            None,
        ));
        let select: Vec<f64> = measured
            .iter()
            .flat_map(|s| s.select_ms.iter())
            .copied()
            .collect();
        if let Some(st) = stats_of(&select) {
            out.push(Measurement::new("select_ms", "ms", st.p99, None, Some(st)));
        }
    }
    let window_gate = window.is_some_and(|w| {
        matches!(w.outcome, Outcome::Measured(_)) && gate_blockers(run, w).is_empty()
    });
    out.extend(m1_measurements(run, window_gate));
    r.notes.push(format!(
        "Features on: {}{}. The renderer's quality governor is fed nothing, so the rung is fixed; \
         an observe-only copy was fed the frame times (rows governor_would_step_down). Low-power \
         mode is never entered. Pick answers are taken between frames and hover requests \
         coalesce, so picks_answered is below picks_asked; picks_drawn counts the pick draws \
         and read-backs submitted.",
        run.features.name(),
        run.ablation
            .as_deref()
            .map_or_else(String::new, |a| format!(" (ablation {a})")),
    ));
    for v in cap_violations(run) {
        r.notes
            .push(format!("NOT VALID: {v} (SDD 19, decision 0004)."));
    }
    for p in pick_shortfalls(run) {
        r.notes.push(format!(
            "PICKS NOT ANSWERED: {p}. Fewer than one in {PICK_ANSWER_SHARE_MIN_INV} hover picks \
             came back, so the run may not pay for picking the way the app does (#276)."
        ));
    }
    let would: u32 = passes(run)
        .iter()
        .map(|(_, _, s)| s.extra.governor.steps_down)
        .sum();
    if would > 0 {
        r.notes.push(format!(
            "The observe-only governor would have stepped the quality down {would} time(s): \
             frames stayed under 45 per second for 2 s at least once, which is a frame-rate \
             finding whether or not the p99 budget holds."
        ));
    }
    out.push(m("city_generate_s", "s", run.city_generate_s));
    out.push(m("scene_build_s", "s", run.scene_build_s));
    out.push(m("instance_bytes", "bytes", run.instance_bytes as f64));
    r.measurements = out;

    if software {
        r.notes.push(
            "Software adapter: these timings prove the harness runs and are never gate numbers \
             (decisions 0001, 0002)."
                .into(),
        );
    }
    if window.is_some_and(|w| w.borderless) {
        r.notes.push(
            "The decorated window could not get the requested inner size; a borderless window \
             was used."
                .into(),
        );
    }
    r.notes.push(
        "Frame time: wall clock from the start of selection for one frame to the start for the \
         next. Window mode presents without waiting for the GPU; offscreen mode waits for the GPU \
         every frame, so it includes GPU time and cannot be paced by a compositor. City \
         generation and scene building are not in frame times. Percentiles are nearest-rank."
            .into(),
    );
    r
}

/// Every measured pass of a run, 3D first, then 2D, with the mode and pass
/// that name it.
fn passes(run: &FrameRun) -> Vec<(&'static str, bool, &Samples)> {
    let mut v = Vec::new();
    for (mode, m) in [("window", &run.window), ("offscreen", &run.offscreen)] {
        let Some(m) = m else { continue };
        if let Some(s) = m.samples() {
            v.push((mode, false, s));
        }
        if let Some(s) = &m.two_d {
            v.push((mode, true, s));
        }
    }
    v
}

/// What the per-frame assertions caught, described; empty when no frame
/// broke a cap (SDD 19, decision 0004).
pub fn cap_violations(run: &FrameRun) -> Vec<String> {
    passes(run)
        .into_iter()
        .filter(|(_, _, s)| s.extra.violations > 0)
        .map(|(mode, two_d, s)| {
            format!(
                "{mode}{}: {} frames over a cap ({})",
                if two_d { " 2D" } else { "" },
                s.extra.violations,
                s.extra.violation_examples.join(", ")
            )
        })
        .collect()
}

/// A pass with picks on answers at least one in this many hover picks;
/// fewer is flagged ([`pick_shortfalls`]). Not a budget: the app's own
/// loop gets an answer every one or two frames (#109), so a share this low
/// means answers are being lost (#276).
pub const PICK_ANSWER_SHARE_MIN_INV: u64 = 10;

/// Fewest picks a pass asks before [`pick_shortfalls`] judges it: the
/// first answers lag a frame or two, so a very short run is not flagged.
pub const PICK_SHORTFALL_MIN_ASKED: u64 = 60;

/// Passes that asked for picks but got fewer than one in
/// [`PICK_ANSWER_SHARE_MIN_INV`] answered, described; empty when picking
/// is off or answers came back.
pub fn pick_shortfalls(run: &FrameRun) -> Vec<String> {
    passes(run)
        .into_iter()
        .filter(|(_, _, s)| {
            let x = &s.extra;
            x.picks_asked >= PICK_SHORTFALL_MIN_ASKED
                && x.picks_answered * PICK_ANSWER_SHARE_MIN_INV < x.picks_asked
        })
        .map(|(mode, two_d, s)| {
            format!(
                "{mode}{}: {} of {} picks answered, {} drawn",
                if two_d { " 2D" } else { "" },
                s.extra.picks_answered,
                s.extra.picks_asked,
                s.extra.picks_drawn
            )
        })
        .collect()
}

fn cap_budget(limit: f64, source: &str) -> Option<Budget> {
    Some(budget(limit, source))
}

/// The M1 feature rows (#118). Counts and caps always carry their budget;
/// label placement time carries its 0.5 ms only under the windowed gate
/// conditions, like the frame times.
fn m1_measurements(run: &FrameRun, window_gate: bool) -> Vec<Measurement> {
    let mut out = Vec::new();
    let f = &run.features;
    let count = |id: &str, v: f64, b: Option<Budget>| Measurement::new(id, "count", v, b, None);
    let max_u32 = |xs: &[u32]| f64::from(xs.iter().copied().max().unwrap_or(0));
    for (two_d, suffix) in [(false, ""), (true, ".2d")] {
        let sel: Vec<&Samples> = passes(run)
            .into_iter()
            .filter(|(_, d, _)| *d == two_d)
            .map(|(_, _, s)| s)
            .collect();
        if sel.is_empty() {
            continue;
        }
        let all = |g: fn(&Extra) -> &Vec<u32>| -> Vec<u32> {
            sel.iter()
                .flat_map(|s| g(&s.extra).iter().copied())
                .collect()
        };
        if two_d {
            // The plain rows are the 3D pass; the 2D pass's caps are
            // asserted and reported on their own.
            let inst: Vec<u32> = sel
                .iter()
                .flat_map(|s| s.instances.iter().copied())
                .collect();
            let draws: Vec<u32> = sel
                .iter()
                .flat_map(|s| s.draw_calls.iter().copied())
                .collect();
            out.push(count(
                "instances.max.2d",
                max_u32(&inst),
                cap_budget(INSTANCE_CAP, "SDD 19, decision 0004"),
            ));
            out.push(count(
                "draw_calls.max.2d",
                max_u32(&draws),
                cap_budget(DRAW_CALL_CAP, "SDD 19"),
            ));
        }
        if f.labels {
            let ms: Vec<f64> = sel
                .iter()
                .flat_map(|s| s.extra.label_ms.iter().copied())
                .collect();
            if let Some(st) = stats_of(&ms) {
                out.push(Measurement::new(
                    &format!("label_place_ms{suffix}"),
                    "ms",
                    st.p99,
                    window_gate.then(|| budget(LABEL_PLACE_LIMIT_MS, "SDD 18.5, 19")),
                    Some(st),
                ));
            }
            out.push(count(
                &format!("labels.max{suffix}"),
                max_u32(&all(|e| &e.labels)),
                cap_budget(f64::from(LABEL_CAP), "SDD 19"),
            ));
        }
        out.push(count(
            &format!("text_draw_calls.max{suffix}"),
            max_u32(&all(|e| &e.text_draws)),
            None,
        ));
        out.push(count(
            &format!("post_draw_calls.max{suffix}"),
            max_u32(&all(|e| &e.post_draws)),
            None,
        ));
        out.push(count(
            &format!("bloom_draw_calls.max{suffix}"),
            max_u32(&all(|e| &e.bloom_draws)),
            None,
        ));
        if f.pick {
            out.push(count(
                &format!("pick_draw_calls.max{suffix}"),
                max_u32(&all(|e| &e.pick_draws)),
                None,
            ));
            let asked: u64 = sel.iter().map(|s| s.extra.picks_asked).sum();
            let answered: u64 = sel.iter().map(|s| s.extra.picks_answered).sum();
            let drawn: u64 = sel.iter().map(|s| s.extra.picks_drawn).sum();
            out.push(count(&format!("picks_asked{suffix}"), asked as f64, None));
            out.push(count(
                &format!("picks_answered{suffix}"),
                answered as f64,
                None,
            ));
            out.push(count(&format!("picks_drawn{suffix}"), drawn as f64, None));
        }
        if f.ribbons {
            out.push(count(
                &format!("ribbons.max{suffix}"),
                max_u32(&all(|e| &e.ribbons)),
                cap_budget(f64::from(RIBBON_CAP), "SDD 6.3, 19"),
            ));
            out.push(count(
                &format!("ribbon_draw_calls.max{suffix}"),
                max_u32(&all(|e| &e.ribbon_draws)),
                None,
            ));
        }
        let started: u64 = sel.iter().map(|s| s.extra.fades_started).sum();
        let popped: u64 = sel.iter().map(|s| s.extra.popped).sum();
        out.push(count(
            &format!("fades.max{suffix}"),
            max_u32(&all(|e| &e.fades)),
            None,
        ));
        out.push(count(
            &format!("fades_started{suffix}"),
            started as f64,
            None,
        ));
        out.push(count(&format!("fades_popped{suffix}"), popped as f64, None));
        // Of the changes of level that wanted a cross-fade, the share that
        // cut instead because both forms did not fit under the caps.
        let wanted = started + popped;
        out.push(Measurement::new(
            &format!("popped_fade_share{suffix}"),
            "ratio",
            if wanted == 0 {
                0.0
            } else {
                popped as f64 / wanted as f64
            },
            None,
            None,
        ));
        let steps: u32 = sel.iter().map(|s| s.extra.governor.steps_down).sum();
        out.push(count(
            &format!("governor_would_step_down{suffix}"),
            f64::from(steps),
            None,
        ));
    }
    let facts = [&run.window, &run.offscreen]
        .into_iter()
        .flatten()
        .find_map(|m| m.facts.as_ref());
    if let Some(facts) = facts {
        out.push(Measurement::new(
            "gpu_instance_bytes",
            "bytes",
            facts.gpu_instance_bytes as f64,
            None,
            None,
        ));
    }
    out
}

/// What the report's `params.m1` records: the features, the bloom and
/// theme in force, the governor and low power, as the issue requires.
fn m1_params(run: &FrameRun, primary: Option<&ModeRun>) -> serde_json::Value {
    let f = &run.features;
    let facts = primary.and_then(|p| p.facts.as_ref());
    let governor = passes(run)
        .into_iter()
        .find(|(_, d, _)| !*d)
        .map(|(_, _, s)| s.extra.governor.clone())
        .unwrap_or_default();
    let render = primary.and_then(|p| p.render.as_ref());
    serde_json::json!({
        "features": f.name(),
        "ablation": run.ablation,
        "switches": {
            "shapes": f.shapes, "floors": f.floors, "labels": f.labels,
            "hdr": f.hdr, "msaa": f.msaa, "bloom": f.bloom, "fades": f.fades,
            "pick": f.pick, "two_d": f.two_d, "ribbons": f.ribbons,
        },
        "theme": facts.map_or_else(|| f.theme.name().to_string(), |x| x.theme.clone()),
        "bloom_in_force": facts.map(|x| x.bloom.clone()),
        "labels_on": f.labels,
        "label_source": "synthetic: made-up names, one to twelve floors a file",
        "floor_source": "synthetic: stand-in symbols from the seed",
        "pick": "one hover pick per frame at the screen centre",
        "ribbon_source": f.ribbons.then_some(
            "synthetic: seeded links, 150 district highways with moving pulses on every frame"
        ),
        "quality_in_force": render.map(crate::RenderInfo::label),
        "governor": {
            "mode": "observe-only: fed the frame times, nothing applied",
            "renderer_rung_start": facts.map(|x| x.rung_start.clone()),
            "renderer_rung_end": facts.map(|x| x.rung_end.clone()),
            "renderer_rung_pinned": facts.is_some_and(|x| x.rung_start == x.rung_end),
            "would_step_down": governor.steps_down,
            "would_step_up": governor.steps_up,
            "lowest_rung": governor.lowest,
            "would_propose_low_power": governor.proposed_low_power,
            "would_step_ribbons": governor.ribbon_steps,
            "lowest_ribbon_detail": governor.lowest_ribbons,
        },
        "low_power": {
            "in_force": false,
            "note": "the suite never enters low-power mode and ignores ATLAS_LOW_POWER",
            "adapter_would_propose": facts.and_then(|x| x.low_power_detected.clone()),
        },
    })
}

/// The per-frame CSV: one row per frame index. Empty cells where a mode was
/// not measured. Selection and counts come from the window run when there
/// is one (both runs fly the same path).
pub fn frame_csv(run: &FrameRun) -> String {
    let win = run.window.as_ref().and_then(ModeRun::samples);
    let off = run.offscreen.as_ref().and_then(ModeRun::samples);
    let mut s =
        String::from("frame,window_ms,offscreen_ms,gpu_pass_ms,select_ms,instances,draw_calls\n");
    let rows = win
        .map(|w| w.frame_ms.len())
        .into_iter()
        .chain(off.map(|o| o.frame_ms.len()))
        .max()
        .unwrap_or(0);
    let f = |v: Option<f64>| v.map_or_else(String::new, |v| format!("{v:.4}"));
    let u = |v: Option<u32>| v.map_or_else(String::new, |v| v.to_string());
    for i in 0..rows {
        let counts = win.or(off);
        let _ = writeln!(
            s,
            "{i},{},{},{},{},{},{}",
            f(win.and_then(|w| w.frame_ms.get(i).copied())),
            f(off.and_then(|o| o.frame_ms.get(i).copied())),
            f(off.and_then(|o| o.gpu_pass_ms.get(i).copied().flatten())),
            f(counts.and_then(|c| c.select_ms.get(i).copied())),
            u(counts.and_then(|c| c.instances.get(i).copied())),
            u(counts.and_then(|c| c.draw_calls.get(i).copied())),
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::super::features::FeatureSet;
    use super::*;

    fn hw() -> Adapter {
        Adapter {
            name: "Test GPU".into(),
            vendor: 0x1002,
            device: 0x73df,
            device_type: "DiscreteGpu".into(),
            backend: "Dx12".into(),
            driver: "d".into(),
            driver_info: "i".into(),
        }
    }

    fn samples(frame_ms: Vec<f64>) -> Samples {
        let n = frame_ms.len();
        Samples {
            frame_ms,
            select_ms: vec![0.5; n],
            gpu_pass_ms: vec![Some(2.0); n],
            instances: vec![3_000; n],
            draw_calls: vec![120; n],
            extra: Default::default(),
        }
    }

    fn window(frame_ms: Vec<f64>, present: &str) -> ModeRun {
        ModeRun {
            adapter: Some(hw()),
            present_mode: Some(present.into()),
            surface: Some(GATE_SIZE),
            borderless: false,
            timestamps: false,
            render: None,
            notes: Vec::new(),
            facts: None,
            two_d: None,
            outcome: Outcome::Measured(samples(frame_ms)),
        }
    }

    fn run(window: Option<ModeRun>, offscreen: Option<ModeRun>) -> FrameRun {
        FrameRun {
            buildings: GATE_BUILDINGS,
            seed: atlas_layout::SyntheticParams::default().seed,
            size: GATE_SIZE,
            mode: FrameMode::Both,
            frames: atlas_scene::DEFAULT_FRAMES,
            extent: (100, 100),
            path_hash: 42,
            synthetic: vec![("seed".into(), "0x1".into())],
            city_generate_s: 1.0,
            scene_build_s: 2.0,
            instance_bytes: 32,
            features: FeatureSet::ALL,
            ablation: None,
            window,
            offscreen,
        }
    }

    fn get<'a>(r: &'a Report, id: &str) -> Option<&'a Measurement> {
        r.measurements.iter().find(|m| m.id == id)
    }

    /// 3,600 samples: `slow` of them at `slow_ms`, the rest at `base_ms`.
    fn set(base_ms: f64, slow: usize, slow_ms: f64) -> Vec<f64> {
        let mut v = vec![base_ms; 3_600 - slow];
        v.extend(std::iter::repeat_n(slow_ms, slow));
        v
    }

    fn verdicts(frame_ms: Vec<f64>, present: &str) -> (Verdict, Verdict) {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run(Some(window(frame_ms, present)), None));
        (
            get(&r, "frame_ms.window").unwrap().verdict,
            get(&r, "frame_ms.window.max").unwrap().verdict,
        )
    }

    #[test]
    fn p99_limit_on_both_sides() {
        // n = 3600: p99 is the sample at rank 3564, so 36 slow frames are
        // still allowed above it and 37 move it.
        assert_eq!(verdicts(set(10.0, 36, 20.0), "Immediate").0, Verdict::Pass);
        assert_eq!(verdicts(set(10.0, 37, 20.0), "Immediate").0, Verdict::Fail);
        assert_eq!(verdicts(set(16.6, 0, 0.0), "Immediate").0, Verdict::Pass);
        assert_eq!(verdicts(set(16.61, 0, 0.0), "Immediate").0, Verdict::Fail);
    }

    #[test]
    fn max_limit_on_both_sides() {
        assert_eq!(
            verdicts(set(10.0, 1, 33.3), "Immediate"),
            (Verdict::Pass, Verdict::Pass)
        );
        // One long frame fails the max even though p99 passes.
        assert_eq!(
            verdicts(set(10.0, 1, 33.31), "Immediate"),
            (Verdict::Pass, Verdict::Fail)
        );
    }

    #[test]
    fn vsync_is_never_a_pass() {
        assert_eq!(
            verdicts(set(5.0, 0, 0.0), "Fifo"),
            (Verdict::Fail, Verdict::Fail)
        );
        assert_eq!(
            verdicts(set(5.0, 0, 0.0), "FifoRelaxed"),
            (Verdict::Fail, Verdict::Fail)
        );
        assert_eq!(
            verdicts(set(5.0, 0, 0.0), "Mailbox"),
            (Verdict::Pass, Verdict::Pass)
        );
        let ctx = Context::new("test").unwrap();
        let mut small = run(Some(window(vec![1.0; 60], "Fifo")), None);
        small.frames = 60;
        small.buildings = 20_000;
        let r = build_report(&ctx, &small);
        assert_eq!(get(&r, "frame_ms.window").unwrap().verdict, Verdict::Fail);
        assert!(r.notes.iter().any(|n| n.contains("NOT VALID")));
    }

    type Change = Box<dyn Fn(&mut FrameRun)>;

    #[test]
    fn no_gate_verdict_off_gate_conditions() {
        let ctx = Context::new("test").unwrap();
        let cases: Vec<Change> = vec![
            Box::new(|r| r.buildings = 999_999),
            Box::new(|r| r.seed = 5),
            Box::new(|r| r.window.as_mut().unwrap().present_mode = Some("unknown".into())),
            Box::new(|r| r.frames = 3_599),
            Box::new(|r| r.window.as_mut().unwrap().surface = Some((2560, 1600))),
            Box::new(|r| r.window.as_mut().unwrap().surface = Some((1280, 720))),
            Box::new(|r| {
                r.window
                    .as_mut()
                    .unwrap()
                    .adapter
                    .as_mut()
                    .unwrap()
                    .device_type = "Cpu".into();
            }),
            Box::new(|r| {
                let a = r.window.as_mut().unwrap().adapter.as_mut().unwrap();
                (a.vendor, a.device) = (0x1414, 0x8c);
            }),
        ];
        for change in cases {
            let mut fr = run(Some(window(set(5.0, 0, 0.0), "Immediate")), None);
            change(&mut fr);
            let r = build_report(&ctx, &fr);
            let p99 = get(&r, "frame_ms.window").unwrap();
            assert_eq!(p99.verdict, Verdict::NoBudget, "{:?}", r.notes);
            assert!(p99.budget.is_none());
            assert!(r.notes.iter().any(|n| n.contains("No gate verdict")));
        }
    }

    #[test]
    fn smaller_surface_is_reported_without_a_verdict() {
        let ctx = Context::new("test").unwrap();
        let mut w = window(set(5.0, 0, 0.0), "Immediate");
        w.surface = Some((2560, 1350));
        w.borderless = true;
        w.notes
            .push("The display could not give a 2560x1440 window.".into());
        let r = build_report(&ctx, &run(Some(w), None));
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!((gpu.surface_width, gpu.surface_height), (2560, 1350));
        assert_eq!(
            get(&r, "frame_ms.window").unwrap().verdict,
            Verdict::NoBudget
        );
        assert!(r.notes.iter().any(|n| n.contains("could not give")));
        assert!(r.notes.iter().any(|n| n.contains("surface 2560x1350")));
    }

    #[test]
    fn software_adapter_detection() {
        let mut a = hw();
        assert!(!a.is_software());
        a.device_type = "Cpu".into();
        assert!(a.is_software());
        let mut warp = hw();
        (warp.vendor, warp.device) = (0x1414, 0x8c);
        assert!(warp.is_software());
    }

    #[test]
    fn caps_and_counts() {
        let ctx = Context::new("test").unwrap();
        let mut w = window(set(5.0, 0, 0.0), "Immediate");
        if let Outcome::Measured(s) = &mut w.outcome {
            s.instances[7] = 4_001;
            s.draw_calls[9] = 200;
        }
        let r = build_report(&ctx, &run(Some(w), None));
        let inst = get(&r, "instances.max").unwrap();
        assert_eq!((inst.value, inst.verdict), (4_001.0, Verdict::Fail));
        let dc = get(&r, "draw_calls.max").unwrap();
        assert_eq!((dc.value, dc.verdict), (200.0, Verdict::Pass));
        for id in [
            "select_ms",
            "city_generate_s",
            "scene_build_s",
            "instance_bytes",
        ] {
            assert!(get(&r, id).is_some(), "{id}");
        }
    }

    #[test]
    fn offscreen_and_gpu_time_are_informational() {
        let ctx = Context::new("test").unwrap();
        let off = ModeRun {
            adapter: Some(hw()),
            present_mode: None,
            surface: Some(GATE_SIZE),
            borderless: false,
            timestamps: true,
            render: None,
            notes: Vec::new(),
            facts: None,
            two_d: None,
            outcome: Outcome::Measured(samples(set(8.0, 0, 0.0))),
        };
        let mut fr = run(None, Some(off));
        fr.mode = FrameMode::Offscreen;
        let r = build_report(&ctx, &fr);
        assert!(get(&r, "frame_ms.window").is_none());
        for id in ["frame_ms.offscreen", "gpu_pass_ms"] {
            let m = get(&r, id).unwrap();
            assert_eq!(m.verdict, Verdict::NoBudget, "{id}");
            assert!(m.stats.is_some());
        }
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!(gpu.present_mode, "none (offscreen)");
        assert_eq!((gpu.surface_width, gpu.surface_height), GATE_SIZE);
    }

    #[test]
    fn aborted_window_is_reported_not_measured() {
        let ctx = Context::new("test").unwrap();
        let fr = run(Some(ModeRun::aborted("the window was covered")), None);
        let r = build_report(&ctx, &fr);
        assert!(get(&r, "frame_ms.window").is_none());
        assert!(get(&r, "instances.max").is_none());
        assert!(r.notes.iter().any(|n| n.contains("the window was covered")));
        assert!(r.gpu.is_none());
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn report_states_gpu_facts_and_round_trips() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(
            &ctx,
            &run(Some(window(set(5.0, 0, 0.0), "Immediate")), None),
        );
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!(gpu.name, "Test GPU");
        assert_eq!(gpu.backend, "Dx12");
        assert_eq!(gpu.present_mode, "Immediate");
        assert_eq!((gpu.surface_width, gpu.surface_height), (2560, 1440));
        assert_eq!(r.params["software_adapter"], false);
        assert_eq!(r.params["frames"], 3600);
        assert_eq!(r.params["seed"], "0xa71a500000000001");
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn csv_has_one_row_per_frame() {
        let off = ModeRun {
            outcome: Outcome::Measured(samples(set(8.0, 0, 0.0))),
            present_mode: None,
            ..window(vec![], "x")
        };
        let fr = run(Some(window(set(5.0, 0, 0.0), "Immediate")), Some(off));
        let csv = frame_csv(&fr);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3_601);
        assert_eq!(
            lines[0],
            "frame,window_ms,offscreen_ms,gpu_pass_ms,select_ms,instances,draw_calls"
        );
        assert_eq!(lines[1], "0,5.0000,8.0000,2.0000,0.5000,3000,120");
        let only_off = run(
            None,
            Some(ModeRun {
                outcome: Outcome::Measured(samples(vec![1.0, 2.0])),
                ..window(vec![], "x")
            }),
        );
        let csv = frame_csv(&only_off);
        assert_eq!(
            csv.lines().nth(2).unwrap(),
            "1,,2.0000,2.0000,0.5000,3000,120"
        );
    }

    /// Samples with the M1 counters filled for `n` frames.
    fn m1_samples(frame_ms: Vec<f64>) -> Samples {
        let n = frame_ms.len();
        let mut s = samples(frame_ms);
        s.extra = Extra {
            label_ms: vec![0.2; n],
            labels: vec![40; n],
            text_draws: vec![2; n],
            post_draws: vec![10; n],
            bloom_draws: vec![9; n],
            pick_draws: vec![1; n],
            ribbons: vec![150; n],
            ribbon_draws: vec![2; n],
            fades: vec![3; n],
            fades_started: 30,
            popped: 10,
            picks_asked: n as u64,
            picks_answered: n as u64 - 1,
            picks_drawn: n as u64,
            governor: GovernorTrace {
                steps_down: 2,
                lowest: Some("no-bloom".into()),
                ..GovernorTrace::default()
            },
            ..Extra::default()
        };
        s
    }

    fn facts() -> Facts {
        Facts {
            bloom: "full".into(),
            theme: "night".into(),
            rung_start: "full".into(),
            rung_end: "full".into(),
            low_power_detected: None,
            gpu_instance_bytes: 1234,
        }
    }

    fn m1_window(frame_ms: Vec<f64>) -> ModeRun {
        let mut w = window(frame_ms.clone(), "Immediate");
        w.facts = Some(facts());
        w.outcome = Outcome::Measured(m1_samples(frame_ms.clone()));
        w.two_d = Some(m1_samples(frame_ms));
        w
    }

    #[test]
    fn m1_rows_carry_their_budgets() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run(Some(m1_window(set(8.0, 0, 0.0))), None));
        // Placement time: budget 0.5 ms under gate conditions.
        let place = get(&r, "label_place_ms").unwrap();
        assert_eq!(place.budget.as_ref().unwrap().limit, 0.5);
        assert_eq!(place.verdict, Verdict::Pass);
        let labels = get(&r, "labels.max").unwrap();
        assert_eq!(
            (labels.value, labels.budget.as_ref().unwrap().limit),
            (40.0, 60.0)
        );
        for id in [
            "labels.max.2d",
            "label_place_ms.2d",
            "frame_ms.window.2d",
            "frame_ms.window.2d.max",
        ] {
            assert!(get(&r, id).is_some(), "{id}");
        }
        assert_eq!(
            get(&r, "frame_ms.window.2d").unwrap().verdict,
            Verdict::Pass
        );
        assert_eq!(get(&r, "bloom_draw_calls.max").unwrap().value, 9.0);
        assert_eq!(get(&r, "pick_draw_calls.max").unwrap().value, 1.0);
        assert_eq!(get(&r, "picks_drawn").unwrap().value, 3600.0);
        assert!(!r.notes.iter().any(|n| n.starts_with("PICKS NOT ANSWERED")));
        assert_eq!(get(&r, "gpu_instance_bytes").unwrap().value, 1234.0);
        // 10 of the 40 changes that wanted a fade popped.
        assert!((get(&r, "popped_fade_share").unwrap().value - 0.25).abs() < 1e-12);
        assert_eq!(get(&r, "governor_would_step_down").unwrap().value, 2.0);
        // Picks asked but hardly answered are flagged, per pass (#276).
        let mut lost = m1_window(set(8.0, 0, 0.0));
        if let Some(s) = &mut lost.two_d {
            s.extra.picks_answered = s.extra.picks_asked / 10 - 1;
        }
        let r = build_report(&ctx, &run(Some(lost), None));
        let flagged: Vec<_> = r
            .notes
            .iter()
            .filter(|n| n.starts_with("PICKS NOT ANSWERED"))
            .collect();
        assert_eq!(flagged.len(), 1, "{flagged:?}");
        assert!(
            flagged[0].contains("window 2D: 359 of 3600"),
            "{}",
            flagged[0]
        );
        // A slow label pass fails its budget.
        let mut slow = m1_window(set(8.0, 0, 0.0));
        if let Outcome::Measured(s) = &mut slow.outcome {
            s.extra.label_ms = vec![0.9; s.frame_ms.len()];
        }
        let r = build_report(&ctx, &run(Some(slow), None));
        assert_eq!(get(&r, "label_place_ms").unwrap().verdict, Verdict::Fail);
    }

    #[test]
    fn label_time_has_no_budget_off_gate_conditions() {
        let ctx = Context::new("test").unwrap();
        let mut fr = run(Some(m1_window(set(8.0, 0, 0.0))), None);
        fr.buildings = 20_000;
        let r = build_report(&ctx, &fr);
        let place = get(&r, "label_place_ms").unwrap();
        assert!(place.budget.is_none());
        assert_eq!(place.verdict, Verdict::NoBudget);
        // The count cap holds anywhere.
        assert!(get(&r, "labels.max").unwrap().budget.is_some());
    }

    #[test]
    fn the_report_records_bloom_governor_labels_and_low_power() {
        let ctx = Context::new("test").unwrap();
        let mut w = m1_window(set(8.0, 0, 0.0));
        w.facts.as_mut().unwrap().low_power_detected = Some("software-adapter".into());
        let mut fr = run(Some(w), None);
        fr.ablation = Some("no-bloom".into());
        let r = build_report(&ctx, &fr);
        let m1 = &r.params["m1"];
        assert_eq!(m1["features"], "all");
        assert_eq!(m1["ablation"], "no-bloom");
        assert_eq!(m1["bloom_in_force"], "full");
        assert_eq!(m1["theme"], "night");
        assert_eq!(m1["labels_on"], true);
        assert_eq!(m1["governor"]["renderer_rung_pinned"], true);
        assert_eq!(m1["governor"]["would_step_down"], 2);
        assert_eq!(m1["governor"]["lowest_rung"], "no-bloom");
        assert_eq!(m1["low_power"]["in_force"], false);
        assert_eq!(m1["low_power"]["adapter_would_propose"], "software-adapter");
        assert_eq!(m1["switches"]["shapes"], true);
    }

    #[test]
    fn a_frame_over_a_cap_is_reported_as_a_violation() {
        let mut w = m1_window(set(8.0, 0, 0.0));
        let fr = run(Some(w.clone()), None);
        assert!(cap_violations(&fr).is_empty());
        if let Outcome::Measured(s) = &mut w.outcome {
            s.extra.violations = 2;
            s.extra.violation_examples = vec!["frame 4: 61 labels, cap 60".into()];
        }
        let v = cap_violations(&run(Some(w), None));
        assert_eq!(v.len(), 1);
        assert!(v[0].contains("window") && v[0].contains("2 frames") && v[0].contains("61 labels"));
    }
}
