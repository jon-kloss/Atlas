//! The report of `atlas-app --bench shell-frame` (story #14): the scripted
//! camera path of the `frame` suite flown inside the Tauri shell with the
//! transparent web layer on top, beside the bare-renderer numbers.
//!
//! Pure and GPU-free, so the report's shape is unit-tested. The shell
//! produces a [`ShellRun`]; [`build_report`] turns it into a [`Report`] named
//! `<label>-shell-frame.json`. Decision 0003: the gate number is the bare
//! renderer, so no frame time here carries a budget or a pass/fail verdict.
//! The statistics are the ones `frame` uses (nearest-rank percentiles).

use std::fmt::Write as _;

use super::gate::{
    Adapter, DRAW_CALL_CAP, GATE_BUILDINGS, GATE_SIZE, INSTANCE_CAP, Outcome, Samples, is_vsync,
};
use crate::{Budget, Comparison, Context, GpuInfo, Measurement, Report, Stats};

/// Suite name, and the middle part of the report file name.
pub const SUITE: &str = "shell-frame";

/// How one pass over the path ended.
pub type PassOutcome = Outcome;

/// Facts about the web layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Webview {
    /// `WebView2`, `WKWebView` or `WebKitGTK`: what the system provides.
    pub kind: String,
    /// The version the system reports, when it does.
    pub version: Option<String>,
}

/// Everything a shell capture produced.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellRun {
    pub buildings: u32,
    pub seed: u64,
    /// Surface size asked for, physical pixels.
    pub requested: (u32, u32),
    pub frames: u32,
    pub extent: (u32, u32),
    pub path_hash: u64,
    pub synthetic: Vec<(String, String)>,
    pub city_generate_s: f64,
    pub scene_build_s: f64,
    pub adapter: Option<Adapter>,
    /// Quality in force, caps and target memory (#228).
    pub render: Option<crate::RenderInfo>,
    /// The present mode in force, as wgpu names it.
    pub present_mode: Option<String>,
    /// The configured surface in physical pixels (decision 0002).
    pub surface: Option<(u32, u32)>,
    pub scale_factor: Option<f64>,
    /// The decorated window could not get the size; a borderless one was used.
    pub borderless: bool,
    pub webview: Webview,
    /// `child` or `content` (#13).
    pub layering: String,
    /// Facts about the run for the notes.
    pub notes: Vec<String>,
    /// The web layer idle: the sample panels shown, nothing animating.
    pub idle: Option<PassOutcome>,
    /// One panel animating continuously (SDD 18.8 claim).
    pub busy_ui: Option<PassOutcome>,
}

fn samples(o: Option<&PassOutcome>) -> Option<&Samples> {
    match o {
        Some(Outcome::Measured(s)) => Some(s),
        _ => None,
    }
}

fn stats_of(values: &[f64]) -> Option<Stats> {
    Stats::from_samples(&mut values.to_vec())
}

fn cap(limit: f64, source: &str) -> Budget {
    Budget {
        limit,
        comparison: Comparison::Le,
        source: source.into(),
    }
}

/// `<label>-shell-frame-times.csv` contents: one row per frame of the path.
pub fn frame_csv(run: &ShellRun) -> String {
    let idle = samples(run.idle.as_ref());
    let busy = samples(run.busy_ui.as_ref());
    let mut s = String::from("frame,shell_ms,busy_ui_ms,select_ms,instances,draw_calls\n");
    let rows = [idle, busy]
        .into_iter()
        .flatten()
        .map(|s| s.frame_ms.len())
        .max()
        .unwrap_or(0);
    let f = |v: Option<f64>| v.map_or_else(String::new, |v| format!("{v:.4}"));
    let u = |v: Option<u32>| v.map_or_else(String::new, |v| v.to_string());
    for i in 0..rows {
        let counts = idle.or(busy);
        let _ = writeln!(
            s,
            "{i},{},{},{},{},{}",
            f(idle.and_then(|x| x.frame_ms.get(i).copied())),
            f(busy.and_then(|x| x.frame_ms.get(i).copied())),
            f(counts.and_then(|x| x.select_ms.get(i).copied())),
            u(counts.and_then(|x| x.instances.get(i).copied())),
            u(counts.and_then(|x| x.draw_calls.get(i).copied())),
        );
    }
    s
}

/// The report for a finished capture.
pub fn build_report(ctx: &Context, run: &ShellRun) -> Report {
    let mut r = ctx.new_report(SUITE);
    let software = run.adapter.as_ref().is_some_and(Adapter::is_software);
    r.render = run.render.clone();
    if let Some(a) = &run.adapter {
        r.gpu = Some(GpuInfo {
            name: a.name.clone(),
            vendor: a.vendor,
            device: a.device,
            device_type: a.device_type.clone(),
            backend: a.backend.clone(),
            driver: a.driver.clone(),
            driver_info: a.driver_info.clone(),
            present_mode: run
                .present_mode
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            surface_width: run.surface.unwrap_or(run.requested).0,
            surface_height: run.surface.unwrap_or(run.requested).1,
        });
    }
    r.params = serde_json::json!({
        "buildings": run.buildings,
        "seed": format!("{:#018x}", run.seed),
        "size": format!("{}x{}", run.requested.0, run.requested.1),
        "frames": run.frames,
        "warmup": "one full pass of the path before each measured pass",
        "path_hash": format!("{:#018x}", run.path_hash),
        "city_extent": format!("{}x{}", run.extent.0, run.extent.1),
        "synthetic": run.synthetic.iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect::<serde_json::Map<_, _>>(),
        "software_adapter": software,
        "window_borderless": run.borderless,
        "scale_factor": run.scale_factor,
        "layout": "overlay",
        "layering": run.layering,
        "webview_kind": run.webview.kind,
        "webview_version": run.webview.version,
        "present_mode": run.present_mode,
        "runs": ["shell", "busy_ui"],
    });

    r.notes.extend(run.notes.iter().cloned());
    let mut out = Vec::new();
    for (id, outcome, label) in [
        ("frame_ms.shell", run.idle.as_ref(), "idle web layer"),
        (
            "frame_ms.shell.busy_ui",
            run.busy_ui.as_ref(),
            "one panel animating",
        ),
    ] {
        match outcome {
            Some(Outcome::Measured(s)) => {
                if let Some(st) = stats_of(&s.frame_ms) {
                    // No budget: the gate number is the bare renderer's
                    // (decision 0003), so the verdict is always `no_budget`.
                    out.push(Measurement::new(id, "ms", st.p99, None, Some(st)));
                }
            }
            Some(Outcome::Aborted(why)) => {
                r.notes
                    .push(format!("Shell run ({label}) not measured: {why}"));
            }
            None => r.notes.push(format!(
                "Shell run ({label}) not made: an earlier run ended."
            )),
        }
    }
    let measured: Vec<&Samples> = [run.idle.as_ref(), run.busy_ui.as_ref()]
        .into_iter()
        .filter_map(|o| samples(o))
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
            Some(cap(INSTANCE_CAP, "SDD 19, decision 0004")),
            None,
        ));
        out.push(Measurement::new(
            "draw_calls.max",
            "count",
            f64::from(max_of(|s| &s.draw_calls)),
            Some(cap(DRAW_CALL_CAP, "SDD 19")),
            None,
        ));
    }
    let m = |id: &str, unit: &str, v: f64| Measurement::new(id, unit, v, None, None);
    out.push(m("city_generate_s", "s", run.city_generate_s));
    out.push(m("scene_build_s", "s", run.scene_build_s));
    if let (Some(a), Some(b)) = (
        samples(run.idle.as_ref()).and_then(|s| stats_of(&s.frame_ms)),
        samples(run.busy_ui.as_ref()).and_then(|s| stats_of(&s.frame_ms)),
    ) {
        r.notes.push(format!(
            "Busy page against idle page, 99th percentile: {:.3} ms against {:.3} ms (difference \
             {:+.3} ms); worst frame {:.3} ms against {:.3} ms. This tests the SDD 18.8 claim \
             that interface work cannot slow the map; read it together with the CSV.",
            b.p99,
            a.p99,
            b.p99 - a.p99,
            b.max,
            a.max
        ));
    }
    r.measurements = out;

    let present = run.present_mode.as_deref().unwrap_or("unknown");
    if is_vsync(present) {
        r.notes.push(format!(
            "Present mode {present}: vsync was on, so frame times are paced by the display and \
             are not renderer cost."
        ));
    } else {
        r.notes.push(format!(
            "Present mode {present}. With a webview composited above the map the operating \
             system's compositor may still pace presentation; a plateau near the display rate is \
             then compositor pacing, not renderer cost."
        ));
    }
    if run.surface != Some(GATE_SIZE) || run.buildings != GATE_BUILDINGS {
        r.notes.push(format!(
            "Not the reference conditions ({} buildings at {}x{}): measured {} buildings at \
             {}. Compare only with a bare-renderer run under the same conditions.",
            GATE_BUILDINGS,
            GATE_SIZE.0,
            GATE_SIZE.1,
            run.buildings,
            run.surface.map_or_else(
                || "an unknown size".to_string(),
                |(w, h)| format!("{w}x{h} physical pixels")
            )
        ));
    }
    if software {
        r.notes.push(
            "Software adapter: these timings prove the harness runs and are never gate numbers \
             (decisions 0001, 0002)."
                .into(),
        );
    }
    r.notes.push(
        "No budget and no pass/fail verdict on any shell frame time: the gate number is the bare \
         renderer's (decision 0003). Frame time is wall clock from the start of selection for \
         one frame to the start for the next, with the shell asking for the next frame as soon as \
         one is presented. City generation and scene building are not in frame times. \
         Percentiles are nearest-rank."
            .into(),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;
    use crate::suites::frame::gate::{Adapter, FrameMode, FrameRun, ModeRun};

    fn samples_of(frame_ms: &[f64]) -> Samples {
        let n = frame_ms.len();
        Samples {
            frame_ms: frame_ms.to_vec(),
            select_ms: vec![0.1; n],
            gpu_pass_ms: vec![None; n],
            instances: vec![3_000; n],
            draw_calls: vec![40; n],
            extra: Default::default(),
        }
    }

    fn adapter(device_type: &str) -> Adapter {
        Adapter {
            name: "Test GPU".into(),
            vendor: 1,
            device: 2,
            device_type: device_type.into(),
            backend: "Metal".into(),
            driver: "d".into(),
            driver_info: "i".into(),
        }
    }

    fn run() -> ShellRun {
        ShellRun {
            buildings: GATE_BUILDINGS,
            seed: 1,
            requested: GATE_SIZE,
            frames: 3_600,
            extent: (1000, 800),
            path_hash: 0xabc,
            synthetic: vec![("k".into(), "v".into())],
            city_generate_s: 1.5,
            scene_build_s: 2.5,
            adapter: Some(adapter("DiscreteGpu")),
            render: None,
            present_mode: Some("Immediate".into()),
            surface: Some(GATE_SIZE),
            scale_factor: Some(2.0),
            borderless: false,
            webview: Webview {
                kind: "WKWebView".into(),
                version: Some("20621".into()),
            },
            layering: "child".into(),
            notes: vec!["a fact".into()],
            idle: Some(Outcome::Measured(samples_of(&[5.0, 6.0, 7.0, 40.0]))),
            busy_ui: Some(Outcome::Measured(samples_of(&[5.0, 6.0, 8.0, 9.0]))),
        }
    }

    fn ctx() -> Context {
        Context::new("test-label").unwrap()
    }

    fn find<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("no measurement {id}"))
    }

    #[test]
    fn report_has_both_runs_without_a_verdict() {
        let r = build_report(&ctx(), &run());
        assert_eq!(r.suite, "shell-frame");
        assert_eq!(r.schema_version, crate::SCHEMA_VERSION);
        assert!(r.measurements.iter().all(|m| m.error.is_none()));
        assert_eq!(r.file_name(), "test-label-shell-frame.json");
        for id in ["frame_ms.shell", "frame_ms.shell.busy_ui"] {
            let m = find(&r, id);
            assert_eq!(m.verdict, Verdict::NoBudget, "{id}");
            assert!(m.budget.is_none(), "{id}");
            let st = m.stats.as_ref().expect("statistics");
            assert!((m.value - st.p99).abs() < 1e-12);
        }
        assert_eq!(find(&r, "frame_ms.shell").stats.as_ref().unwrap().max, 40.0);
        // Nothing in the report may be a frame-time pass or fail.
        assert!(
            r.measurements
                .iter()
                .filter(|m| m.id.starts_with("frame_ms"))
                .all(|m| m.verdict == Verdict::NoBudget)
        );
        assert_eq!(find(&r, "instances.max").value, 3_000.0);
        assert_eq!(find(&r, "draw_calls.max").value, 40.0);
        assert_eq!(find(&r, "instances.max").verdict, Verdict::Pass);
        assert_eq!(r.params["webview_kind"], "WKWebView");
        assert_eq!(r.params["webview_version"], "20621");
        assert_eq!(r.params["present_mode"], "Immediate");
        assert_eq!(r.params["layout"], "overlay");
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!((gpu.surface_width, gpu.surface_height), (2560, 1440));
        assert_eq!(gpu.present_mode, "Immediate");
        assert!(r.notes.iter().any(|n| n.contains("Busy page against idle")));
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn aborted_runs_are_notes_not_measurements() {
        let mut run = run();
        run.busy_ui = Some(Outcome::Aborted("the window was closed".into()));
        let r = build_report(&ctx(), &run);
        assert!(r.measurements.iter().any(|m| m.id == "frame_ms.shell"));
        assert!(
            r.measurements
                .iter()
                .all(|m| m.id != "frame_ms.shell.busy_ui")
        );
        assert!(r.notes.iter().any(|n| n.contains("the window was closed")));

        run.idle = Some(Outcome::Aborted("skipped: no adapter".into()));
        run.busy_ui = None;
        run.adapter = None;
        let r = build_report(&ctx(), &run);
        assert!(r.measurements.iter().all(|m| !m.id.starts_with("frame_ms")));
        assert!(r.gpu.is_none());
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn vsync_and_off_gate_runs_are_noted() {
        let mut run = run();
        run.present_mode = Some("Fifo".into());
        run.surface = Some((1280, 720));
        run.adapter = Some(adapter("Cpu"));
        let r = build_report(&ctx(), &run);
        let notes = r.notes.join("\n");
        assert!(notes.contains("vsync was on"));
        assert!(notes.contains("Not the reference conditions"));
        assert!(notes.contains("Software adapter"));
        assert_eq!(r.params["software_adapter"], true);
        assert_eq!(
            find(&r, "frame_ms.shell").verdict,
            Verdict::NoBudget,
            "still no verdict"
        );
    }

    /// The shell flies the same path as the `frame` suite: its report carries
    /// the very hash `frame` computes for the same city and frame count.
    #[test]
    fn path_hash_equals_the_frame_suite_for_the_same_inputs() {
        let extent = (1000, 800);
        let frames = 3_600;
        let expected = super::super::path_hash_of(extent, frames);
        let frame_report = {
            let adapter = adapter("DiscreteGpu");
            let mode = ModeRun {
                adapter: Some(adapter),
                present_mode: Some("Immediate".into()),
                surface: Some(GATE_SIZE),
                borderless: false,
                timestamps: false,
                render: None,
                notes: vec![],
                facts: None,
                two_d: None,
                outcome: Outcome::Measured(samples_of(&[5.0, 6.0])),
            };
            let fr = FrameRun {
                buildings: GATE_BUILDINGS,
                seed: 1,
                size: GATE_SIZE,
                mode: FrameMode::Window,
                frames,
                extent,
                path_hash: expected,
                synthetic: vec![],
                city_generate_s: 0.0,
                scene_build_s: 0.0,
                instance_bytes: 0,
                features: crate::suites::frame::features::FeatureSet::ALL,
                ablation: None,
                window: Some(mode),
                offscreen: None,
            };
            crate::suites::frame::gate::build_report(&ctx(), &fr)
        };
        let mut sr = run();
        sr.extent = extent;
        sr.frames = frames;
        sr.path_hash = expected;
        let shell_report = build_report(&ctx(), &sr);
        assert_eq!(
            shell_report.params["path_hash"],
            frame_report.params["path_hash"]
        );
        assert_eq!(shell_report.params["frames"], frame_report.params["frames"]);
    }

    #[test]
    fn csv_has_one_row_per_frame() {
        let csv = frame_csv(&run());
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "frame,shell_ms,busy_ui_ms,select_ms,instances,draw_calls"
        );
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[1], "0,5.0000,5.0000,0.1000,3000,40");
        let mut run = run();
        run.busy_ui = None;
        assert!(
            frame_csv(&run)
                .lines()
                .nth(1)
                .unwrap()
                .starts_with("0,5.0000,,")
        );
    }
}
