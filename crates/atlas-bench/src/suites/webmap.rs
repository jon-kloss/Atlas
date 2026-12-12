//! `webmap-frame` (story #16, decision 0016): the frame benchmark's camera
//! path flown by the renderer compiled to WebAssembly, drawing into a canvas
//! inside the webview.
//!
//! The run itself happens in a webview, so this is not a registered suite:
//! `atlas-app --bench webmap-frame --host-label <l>` opens the page
//! (`ui/webmap.html`), receives its [`WebmapResult`] and calls
//! [`build_report`] and [`frame_csv`] here. Everything in this module is pure,
//! so the report shape is unit-tested.
//!
//! Informational only: every measurement is `no_budget`. A browser cannot
//! turn vsync off, so frame intervals plateau at the display rate; the report
//! says so and also gives CPU time inside WebAssembly, GPU time where
//! timestamp queries work, and counts of long frames.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::frame::gate::Adapter;
use crate::{Context, GpuInfo, Measurement, Report, Stats};

/// Suite name, and the middle of the report file name
/// (`<label>-webmap-frame.json`).
pub const SUITE: &str = "webmap-frame";
/// Version of [`WebmapResult`] the page sends.
pub const RESULT_VERSION: u32 = 1;
/// One frame at 60 Hz, as the story counts long frames (ms).
pub const LONG_FRAME_MS: f64 = 16.7;
/// Two frames at 60 Hz (ms).
pub const VERY_LONG_FRAME_MS: f64 = 33.3;
/// SDD 19 and decision 0004 (reported, not judged, in this suite).
pub const INSTANCE_CAP: u32 = 4_000;
/// SDD 19 (reported, not judged, in this suite).
pub const DRAW_CALL_CAP: u32 = 200;

/// Facts about the webview the page measured itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebviewFacts {
    pub user_agent: String,
    pub device_pixel_ratio: f64,
    pub cross_origin_isolated: bool,
    /// Smallest step of `performance.now()` the page saw, ms.
    pub timer_resolution_ms: f64,
    /// CSS pixels.
    pub inner_width: f64,
    pub inner_height: f64,
}

/// The adapter as wgpu reports it inside the page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebAdapter {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub device_type: String,
    /// `BrowserWebGpu` or `Gl` (WebGL2).
    pub backend: String,
    pub driver: String,
    pub driver_info: String,
}

/// Run facts from `WebMap.facts()`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebFacts {
    pub buildings: u32,
    pub seed: String,
    pub frames: u32,
    pub extent_w: u32,
    pub extent_h: u32,
    pub path_hash: String,
    pub surface_w: u32,
    pub surface_h: u32,
    pub surface_format: String,
    pub present_mode: String,
    pub gpu_timing: bool,
    pub generate_ms: f64,
    pub scene_build_ms: f64,
    pub renderer_start_ms: f64,
    pub upload_ms: f64,
    pub instance_bytes: f64,
    /// Quality in force, caps and target memory (#228); absent from pages
    /// built before it.
    pub render: Option<crate::RenderInfo>,
}

/// One measured frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameSample {
    /// requestAnimationFrame time of this frame to that of the next, ms.
    pub interval_ms: f64,
    /// The `frame()` call into WebAssembly, timed by the page, ms.
    pub cpu_ms: f64,
    /// The same call timed inside WebAssembly, ms.
    pub wasm_frame_ms: f64,
    pub select_ms: f64,
    pub encode_ms: f64,
    pub gpu_ms: Option<f64>,
    pub instances: u32,
    pub plate_instances: u32,
    pub draw_calls: u32,
}

/// What the page sends when the measured pass is over, or when it failed
/// (`error` set, the rest possibly missing).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebmapResult {
    pub version: u32,
    pub error: Option<String>,
    pub webview: WebviewFacts,
    pub adapter: Option<WebAdapter>,
    pub facts: Option<WebFacts>,
    /// `WebGPU` or `WebGL2`.
    pub backend: String,
    /// Size of the `.wasm` file the page loaded.
    pub wasm_bytes: f64,
    /// Fetching and instantiating the module, ms.
    pub wasm_load_ms: f64,
    /// `performance.now()` when the first frame had been submitted: from
    /// navigation start, through loading, city generation and scene build in
    /// WebAssembly, to the first frame.
    pub load_to_first_frame_ms: f64,
    pub wasm_memory_after_setup_bytes: f64,
    pub wasm_memory_end_bytes: f64,
    pub frames_skipped: u32,
    pub samples: Vec<FrameSample>,
}

/// What the shell knows about the run.
#[derive(Clone, Debug, PartialEq)]
pub struct WebmapHost {
    /// `WebView2`, `WKWebView` or `WebKitGTK`.
    pub webview_kind: String,
    /// The webview version Tauri reports, or `unknown`.
    pub webview_version: String,
    /// Requested canvas size in device pixels.
    pub requested_size: (u32, u32),
    /// The window's inner size in physical pixels, as the shell measured it.
    pub window_inner: Option<(u32, u32)>,
    pub scale_factor: Option<f64>,
    /// The path hash computed natively for the extent the page reported.
    pub native_path_hash: Option<u64>,
}

/// The webview kind for an OS name (`std::env::consts::OS`).
#[must_use]
pub fn webview_kind(os: &str) -> &'static str {
    match os {
        "windows" => "WebView2",
        "macos" | "ios" => "WKWebView",
        "linux" | "freebsd" | "openbsd" | "netbsd" | "dragonfly" => "WebKitGTK",
        _ => "unknown",
    }
}

/// Parses `0x`-prefixed hex as the page writes it.
fn parse_hash(s: &str) -> Option<u64> {
    u64::from_str_radix(s.strip_prefix("0x")?, 16).ok()
}

/// Whether the path the page flew is the native one. `None` when either
/// side is missing.
#[must_use]
pub fn path_matches(result: &WebmapResult, host: &WebmapHost) -> Option<bool> {
    let page = parse_hash(&result.facts.as_ref()?.path_hash)?;
    Some(page == host.native_path_hash?)
}

fn stats(values: impl IntoIterator<Item = f64>) -> Option<Stats> {
    Stats::from_samples(&mut values.into_iter().collect::<Vec<_>>())
}

fn with_stats(out: &mut Vec<Measurement>, id: &str, values: impl IntoIterator<Item = f64>) {
    if let Some(st) = stats(values) {
        out.push(Measurement::new(id, "ms", st.p99, None, Some(st)));
    }
}

/// The report for a finished (or failed) web map run. Every measurement is
/// `no_budget` (story #16: informational, no verdicts).
#[must_use]
pub fn build_report(ctx: &Context, host: &WebmapHost, result: &WebmapResult) -> Report {
    let mut r = ctx.new_report(SUITE);
    let facts = result.facts.clone().unwrap_or_default();
    let adapter = result.adapter.clone().unwrap_or_default();
    let software = result.adapter.as_ref().is_some_and(|a| {
        Adapter {
            name: a.name.clone(),
            vendor: a.vendor,
            device: a.device,
            device_type: a.device_type.clone(),
            backend: a.backend.clone(),
            driver: a.driver.clone(),
            driver_info: a.driver_info.clone(),
        }
        .is_software()
    });
    if result.adapter.is_some() {
        r.gpu = Some(GpuInfo {
            name: adapter.name.clone(),
            vendor: adapter.vendor,
            device: adapter.device,
            device_type: adapter.device_type.clone(),
            backend: adapter.backend.clone(),
            driver: adapter.driver.clone(),
            driver_info: adapter.driver_info.clone(),
            present_mode: facts.present_mode.clone(),
            surface_width: facts.surface_w,
            surface_height: facts.surface_h,
        });
    }
    r.render = facts.render.clone();
    let matches = path_matches(result, host);
    let size = |s: Option<(u32, u32)>| s.map(|(w, h)| format!("{w}x{h}"));
    r.params = serde_json::json!({
        "webview": host.webview_kind,
        "webview_version": host.webview_version,
        "user_agent": result.webview.user_agent,
        "backend": result.backend,
        "canvas_size": format!("{}x{}", facts.surface_w, facts.surface_h),
        "requested_size": size(Some(host.requested_size)),
        "window_inner_physical": size(host.window_inner),
        "scale_factor": host.scale_factor,
        "device_pixel_ratio": result.webview.device_pixel_ratio,
        "css_viewport": format!("{}x{}", result.webview.inner_width, result.webview.inner_height),
        "cross_origin_isolated": result.webview.cross_origin_isolated,
        "surface_format": facts.surface_format,
        "buildings": facts.buildings,
        "seed": facts.seed,
        "frames": facts.frames,
        "warmup": "one full pass of the path before the measured pass",
        "city_extent": format!("{}x{}", facts.extent_w, facts.extent_h),
        "path_hash": facts.path_hash,
        "path_hash_native": host.native_path_hash.map(|h| format!("{h:#018x}")),
        "path_hash_matches": matches,
        "timestamp_query": facts.gpu_timing,
        "software_adapter": software,
        "driven_by": "requestAnimationFrame",
    });

    let count = |id: &str, v: f64| Measurement::new(id, "count", v, None, None);
    let ms = |id: &str, v: f64| Measurement::new(id, "ms", v, None, None);
    let bytes = |id: &str, v: f64| Measurement::new(id, "bytes", v, None, None);
    let mut out = Vec::new();
    let s = &result.samples;
    if !s.is_empty() {
        with_stats(
            &mut out,
            "frame_interval_ms",
            s.iter().map(|f| f.interval_ms),
        );
        let over = |limit: f64| s.iter().filter(|f| f.interval_ms > limit).count() as f64;
        out.push(count("frames_over_16_7ms", over(LONG_FRAME_MS)));
        out.push(count("frames_over_33_3ms", over(VERY_LONG_FRAME_MS)));
        with_stats(&mut out, "cpu_frame_ms", s.iter().map(|f| f.cpu_ms));
        with_stats(&mut out, "select_ms", s.iter().map(|f| f.select_ms));
        with_stats(&mut out, "encode_ms", s.iter().map(|f| f.encode_ms));
        let gpu: Vec<f64> = s.iter().filter_map(|f| f.gpu_ms).collect();
        let gpu_frames = gpu.len();
        with_stats(&mut out, "gpu_pass_ms", gpu);
        out.push(count("gpu_timed_frames", gpu_frames as f64));
        let max = |f: fn(&FrameSample) -> u32| s.iter().map(f).max().unwrap_or(0);
        let (instances, draws) = (max(|f| f.instances), max(|f| f.draw_calls));
        out.push(count("instances.max", f64::from(instances)));
        out.push(count("draw_calls.max", f64::from(draws)));
        out.push(count("frames_measured", s.len() as f64));
        r.notes.push(if instances <= INSTANCE_CAP && draws <= DRAW_CALL_CAP {
            format!(
                "Caps held: at most {instances} building instances (cap {INSTANCE_CAP}, decision \
                 0004) and {draws} draw calls (cap {DRAW_CALL_CAP}, SDD 19) per frame; same \
                 selection code as the native frame benchmark."
            )
        } else {
            format!(
                "CAPS EXCEEDED: {instances} building instances (cap {INSTANCE_CAP}) or {draws} \
                 draw calls (cap {DRAW_CALL_CAP}) in one frame."
            )
        });
        if gpu_frames == 0 {
            r.notes.push(if facts.gpu_timing {
                "GPU pass time: timestamp queries were enabled but no value was read back.".into()
            } else {
                "GPU pass time not recorded: the adapter offers no timestamp queries.".into()
            });
        }
    }
    if result.error.is_none() || result.facts.is_some() {
        out.push(count("frames_skipped", f64::from(result.frames_skipped)));
        out.push(ms("load_to_first_frame_ms", result.load_to_first_frame_ms));
        out.push(ms("wasm_load_ms", result.wasm_load_ms));
        out.push(ms("city_generate_ms", facts.generate_ms));
        out.push(ms("scene_build_ms", facts.scene_build_ms));
        out.push(ms("renderer_start_ms", facts.renderer_start_ms));
        out.push(ms("upload_ms", facts.upload_ms));
        out.push(bytes("wasm_file_bytes", result.wasm_bytes));
        out.push(bytes(
            "wasm_heap_after_setup_bytes",
            result.wasm_memory_after_setup_bytes,
        ));
        out.push(bytes("wasm_heap_bytes", result.wasm_memory_end_bytes));
        out.push(bytes("instance_bytes", facts.instance_bytes));
        out.push(ms(
            "timer_resolution_ms",
            result.webview.timer_resolution_ms,
        ));
    }
    // Drop anything JSON cannot hold rather than fail the whole report.
    out.retain(|m| m.value.is_finite());
    r.measurements = out;

    if let Some(e) = &result.error {
        r.notes
            .push(format!("The web map did not run to the end: {e}"));
    }
    match matches {
        Some(true) => r.notes.push(
            "Camera path: the page's path hash equals the native one for the same extent and \
             frame count, so this run flew the frame benchmark's path."
                .into(),
        ),
        Some(false) => r.notes.push(
            "PATH MISMATCH: the page's path hash differs from the native one; these frames are \
             not the frame benchmark's path."
                .into(),
        ),
        None => r
            .notes
            .push("Camera path not checked: the page sent no path hash.".into()),
    }
    r.notes.push(
        "frame_interval_ms cannot show headroom above the display rate: a browser always paces \
         requestAnimationFrame to the display (vsync cannot be turned off), so intervals plateau \
         at the refresh period (16.7 ms at 60 Hz). Compare with the native frame suite through \
         cpu_frame_ms, gpu_pass_ms and the long-frame counts, not through frame_interval_ms."
            .into(),
    );
    r.notes.push(format!(
        "Clock: performance.now() steps of {:.3} ms were observed (cross-origin isolated: {}). \
         WebKit rounds to 1 ms unless the page is cross-origin isolated; CPU times below that \
         step are quantised.",
        result.webview.timer_resolution_ms, result.webview.cross_origin_isolated
    ));
    r.notes.push(
        "cpu_frame_ms is the page's timing of one frame() call into WebAssembly: selection, \
         batching, encoding and submitting. Selection, encoding and frame times are measured \
         with performance.now() inside the page. No verdicts: decision 0016 makes this \
         comparison informational."
            .into(),
    );
    if facts.surface_w != host.requested_size.0 || facts.surface_h != host.requested_size.1 {
        r.notes.push(format!(
            "The canvas backing size {}x{} differs from the requested {}x{}.",
            facts.surface_w, facts.surface_h, host.requested_size.0, host.requested_size.1
        ));
    }
    if result.adapter.is_some()
        && adapter.backend == "Gl"
        && matches!(host.webview_kind.as_str(), "WKWebView" | "WebKitGTK")
    {
        r.notes.push(
            "WebKit masks the WebGL renderer string: the adapter name and vendor may not be the \
             real GPU, and a software rasteriser cannot be recognised from them."
                .into(),
        );
    }
    if software {
        r.notes.push(
            "Software adapter: these timings prove the page runs and are never comparison \
             numbers (decisions 0001, 0002)."
                .into(),
        );
    }
    r
}

/// The per-frame CSV (`<label>-webmap-frame-times.csv`).
#[must_use]
pub fn frame_csv(result: &WebmapResult) -> String {
    let mut s = String::from(
        "frame,interval_ms,cpu_ms,wasm_frame_ms,select_ms,encode_ms,gpu_pass_ms,instances,\
         plate_instances,draw_calls\n",
    );
    for (i, f) in result.samples.iter().enumerate() {
        let _ = writeln!(
            s,
            "{i},{:.4},{:.4},{:.4},{:.4},{:.4},{},{},{},{}",
            f.interval_ms,
            f.cpu_ms,
            f.wasm_frame_ms,
            f.select_ms,
            f.encode_ms,
            f.gpu_ms.map_or_else(String::new, |v| format!("{v:.4}")),
            f.instances,
            f.plate_instances,
            f.draw_calls,
        );
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    fn host(hash: Option<u64>) -> WebmapHost {
        WebmapHost {
            webview_kind: "WebView2".into(),
            webview_version: "140.0".into(),
            requested_size: (2560, 1440),
            window_inner: Some((2560, 1440)),
            scale_factor: Some(1.0),
            native_path_hash: hash,
        }
    }

    fn sample(interval: f64, gpu: Option<f64>) -> FrameSample {
        FrameSample {
            interval_ms: interval,
            cpu_ms: 1.5,
            wasm_frame_ms: 1.4,
            select_ms: 0.3,
            encode_ms: 0.9,
            gpu_ms: gpu,
            instances: 3_500,
            plate_instances: 40,
            draw_calls: 150,
        }
    }

    fn result() -> WebmapResult {
        WebmapResult {
            version: RESULT_VERSION,
            error: None,
            webview: WebviewFacts {
                user_agent: "test".into(),
                device_pixel_ratio: 2.0,
                cross_origin_isolated: false,
                timer_resolution_ms: 1.0,
                inner_width: 1280.0,
                inner_height: 720.0,
            },
            adapter: Some(WebAdapter {
                name: "gpu".into(),
                device_type: "DiscreteGpu".into(),
                backend: "BrowserWebGpu".into(),
                ..WebAdapter::default()
            }),
            facts: Some(WebFacts {
                buildings: 1_000_000,
                frames: 4,
                extent_w: 100,
                extent_h: 100,
                path_hash: "0x00000000000000ff".into(),
                surface_w: 2560,
                surface_h: 1440,
                present_mode: "Fifo".into(),
                gpu_timing: true,
                ..WebFacts::default()
            }),
            backend: "WebGPU".into(),
            wasm_bytes: 4.0e6,
            samples: vec![
                sample(16.6, Some(2.0)),
                sample(16.8, None),
                sample(40.0, Some(3.0)),
                sample(16.7, Some(2.5)),
            ],
            ..WebmapResult::default()
        }
    }

    fn get<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements
            .iter()
            .find(|m| m.id == id)
            .unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn report_lists_every_measurement_without_verdicts() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &host(Some(0xff)), &result());
        assert_eq!(r.suite, "webmap-frame");
        assert_eq!(r.file_name(), "test-webmap-frame.json");
        for id in [
            "frame_interval_ms",
            "frames_over_16_7ms",
            "frames_over_33_3ms",
            "cpu_frame_ms",
            "select_ms",
            "encode_ms",
            "gpu_pass_ms",
            "gpu_timed_frames",
            "instances.max",
            "draw_calls.max",
            "frames_measured",
            "frames_skipped",
            "load_to_first_frame_ms",
            "wasm_load_ms",
            "city_generate_ms",
            "scene_build_ms",
            "renderer_start_ms",
            "upload_ms",
            "wasm_file_bytes",
            "wasm_heap_after_setup_bytes",
            "wasm_heap_bytes",
            "instance_bytes",
            "timer_resolution_ms",
        ] {
            get(&r, id);
        }
        assert!(
            r.measurements
                .iter()
                .all(|m| m.verdict == Verdict::NoBudget)
        );
        assert!(r.measurements.iter().all(|m| m.budget.is_none()));
        assert_eq!(get(&r, "frames_over_16_7ms").value, 2.0);
        assert_eq!(get(&r, "frames_over_33_3ms").value, 1.0);
        assert_eq!(get(&r, "gpu_timed_frames").value, 3.0);
        assert_eq!(
            get(&r, "frame_interval_ms").stats.as_ref().unwrap().max,
            40.0
        );
        assert_eq!(r.params["backend"], "WebGPU");
        assert_eq!(r.params["webview"], "WebView2");
        assert_eq!(r.params["canvas_size"], "2560x1440");
        assert_eq!(r.params["path_hash_matches"], true);
        let gpu = r.gpu.as_ref().unwrap();
        assert_eq!((gpu.surface_width, gpu.surface_height), (2560, 1440));
        assert_eq!(gpu.present_mode, "Fifo");
        assert!(r.notes.iter().any(|n| n.contains("cannot show headroom")));
        assert!(r.notes.iter().any(|n| n.starts_with("Caps held")));
        // The file round-trips.
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn path_mismatch_and_caps_are_flagged() {
        let ctx = Context::new("test").unwrap();
        let mut res = result();
        res.samples[1].instances = 4_001;
        let r = build_report(&ctx, &host(Some(0xfe)), &res);
        assert_eq!(r.params["path_hash_matches"], false);
        assert!(r.notes.iter().any(|n| n.starts_with("PATH MISMATCH")));
        assert!(r.notes.iter().any(|n| n.starts_with("CAPS EXCEEDED")));
        assert_eq!(path_matches(&res, &host(None)), None);
    }

    #[test]
    fn failed_run_still_makes_a_report() {
        let ctx = Context::new("test").unwrap();
        let res: WebmapResult =
            serde_json::from_str(r#"{"version":1,"error":"no adapter","user_agent":"x"}"#).unwrap();
        let r = build_report(&ctx, &host(Some(1)), &res);
        assert!(r.measurements.is_empty());
        assert!(r.gpu.is_none());
        assert!(r.notes.iter().any(|n| n.contains("no adapter")));
        r.to_json().unwrap();
    }

    #[test]
    fn software_adapter_is_noted() {
        let ctx = Context::new("test").unwrap();
        let mut res = result();
        res.adapter.as_mut().unwrap().device_type = "Cpu".into();
        let r = build_report(&ctx, &host(Some(0xff)), &res);
        assert_eq!(r.params["software_adapter"], true);
        assert!(r.notes.iter().any(|n| n.starts_with("Software adapter")));
    }

    #[test]
    fn csv_has_one_row_per_frame() {
        let csv = frame_csv(&result());
        let lines: Vec<_> = csv.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("frame,interval_ms,"));
        assert!(lines[2].contains(",,3500,"), "{}", lines[2]);
    }

    #[test]
    fn webview_kinds() {
        assert_eq!(webview_kind("windows"), "WebView2");
        assert_eq!(webview_kind("macos"), "WKWebView");
        assert_eq!(webview_kind("linux"), "WebKitGTK");
    }

    #[test]
    fn page_result_shape_parses() {
        // The shape ui/src/webmap/main.ts sends (abridged).
        let json = r#"{"version":1,"webview":{"user_agent":"ua","device_pixel_ratio":1,
            "cross_origin_isolated":false,"timer_resolution_ms":0.1,"inner_width":640,
            "inner_height":360},"adapter":{"name":"","vendor":0,"device":0,"device_type":"Cpu",
            "backend":"BrowserWebGpu","driver":"","driver_info":""},"facts":{"buildings":20000,
            "seed":"0xa71a500000000001","frames":60,"extent_w":1217,"extent_h":849,
            "path_hash":"0x46b50993877325d0","surface_w":640,"surface_h":360,
            "surface_format":"Rgba8Unorm","present_mode":"Fifo","gpu_timing":true,
            "generate_ms":75,"scene_build_ms":11.2,"renderer_start_ms":85.8,"upload_ms":2.9,
            "instance_bytes":1044096},"backend":"WebGPU","wasm_bytes":4484848,
            "wasm_load_ms":74.4,"load_to_first_frame_ms":435.5,
            "wasm_memory_after_setup_bytes":4456448,"frames_skipped":0,
            "wasm_memory_end_bytes":4456448,"samples":[{"interval_ms":16.7,"cpu_ms":0.3,
            "wasm_frame_ms":0.3,"select_ms":0,"encode_ms":0.2,"gpu_ms":null,"instances":9,
            "plate_instances":9,"draw_calls":3}]}"#;
        let res: WebmapResult = serde_json::from_str(json).unwrap();
        assert_eq!(res.samples.len(), 1);
        assert_eq!(res.facts.as_ref().unwrap().extent_w, 1217);
        // The native path hash for this extent and frame count.
        let native = atlas_scene::path_hash(&atlas_scene::poses((1217, 849), 60));
        assert_eq!(path_matches(&res, &host(Some(native))), Some(true));
    }
}
