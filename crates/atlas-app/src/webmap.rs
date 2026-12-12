//! The in-webview map comparison (story #16, decision 0016).
//!
//! `atlas-app --webmap` opens `ui/webmap.html`, where the renderer compiled to
//! WebAssembly draws the synthetic city into a canvas **inside** the webview
//! and flies the frame benchmark's camera path. `atlas-app --bench
//! webmap-frame --host-label <l>` does the same as a measured run and writes
//! `<l>-webmap-frame.json` and `<l>-webmap-frame-times.csv`.
//!
//! This is a measurement of the alternative only. The default shell
//! ([`crate::run`]) is untouched: it never loads this page and still draws
//! the map natively under a transparent webview (SDD 18.8).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use crate::pagewatch::{PAGE_CONTACT_DEADLINE, PageWatch, no_contact_message};

use atlas_bench::suites::webmap::{
    self, RESULT_VERSION, SUITE, WebmapHost, WebmapResult, build_report, frame_csv,
};
use atlas_bench::{Context, Verdict};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// Usage of the web map options, appended to the shell's usage.
pub const USAGE: &str = "\
usage: atlas-app --webmap [run options]
       atlas-app --bench webmap-frame --host-label <label> [--out <dir>] [run options]

  The M0 in-webview map comparison (#16): the renderer compiled to WebAssembly
  draws the city in a canvas inside the webview. Build the WebAssembly module
  first: pnpm --dir ui webmap:wasm
  Shell options (--layout, ATLAS_LAYOUT, --layering, --overlay-check) do not
  apply: there is no native surface and no compositing self-test.

  --webmap                fly the camera path in the web map, without measuring
  --bench webmap-frame    warm-up pass, measured pass, then write
                          <label>-webmap-frame.json and -times.csv and exit
  --host-label <label>    1 to 32 characters of a-z, 0-9 and '-' (never the
                          real hostname)
  --out <dir>             report folder (default: docs/reports/m0 in the
                          workspace, else the current folder)

run options:
  --buildings N           synthetic city size, 1 to 100,000,000 (default 1000000)
  --seed S                decimal or 0x hex (default: the generator's seed)
  --frames N              frames per pass, 1 to 10,000,000 (default 3600)
  --size WxH              canvas size in device pixels (default 2560x1440)
  --quality Q             render quality: high (default), hdr, msaa or low, the M0
                          path";

/// Label of the web map window.
const WINDOW: &str = "webmap";
/// A bench run that has not reported after this long is abandoned.
const WATCHDOG: Duration = Duration::from_secs(60 * 60);

/// Parsed web map options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebmapOptions {
    /// Measure and write a report (`--bench webmap-frame`).
    pub bench: bool,
    pub host_label: Option<String>,
    pub out: Option<PathBuf>,
    pub buildings: u32,
    /// As typed; checked by the page (decimal or `0x` hex).
    pub seed: Option<String>,
    pub frames: u32,
    pub size: (u32, u32),
    /// `--quality` as typed (checked here, parsed again by the page);
    /// `None` is the renderer's default.
    pub quality: Option<String>,
}

impl Default for WebmapOptions {
    fn default() -> Self {
        Self {
            bench: false,
            host_label: None,
            out: None,
            buildings: 1_000_000,
            seed: None,
            frames: atlas_scene::DEFAULT_FRAMES,
            size: (2560, 1440),
            quality: None,
        }
    }
}

impl WebmapOptions {
    /// Whether these arguments ask for the web map rather than the shell.
    pub fn wanted<S: AsRef<str>>(args: &[S]) -> bool {
        let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
        args.iter().enumerate().any(|(i, &a)| {
            a == "--webmap"
                || a == format!("--bench={SUITE}")
                || (a == "--bench" && args.get(i + 1) == Some(&SUITE))
        })
    }

    /// Parses the arguments after the program name.
    pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<Self, String> {
        let mut o = Self::default();
        let mut webmap = false;
        let mut it = args.iter().map(AsRef::as_ref);
        while let Some(arg) = it.next() {
            let (name, inline) = match arg.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(v)),
                _ => (arg, None),
            };
            let mut value = |what: &str| {
                inline
                    .map(str::to_owned)
                    .or_else(|| it.next().map(str::to_owned))
                    .ok_or_else(|| format!("{name} needs a value: {what}"))
            };
            match name {
                "--webmap" if inline.is_none() => webmap = true,
                "-h" | "--help" => return Err("help".into()),
                "--bench" => {
                    let suite = value("webmap-frame")?;
                    if o.bench {
                        return Err("--bench given twice: one bench per run".into());
                    }
                    if suite != SUITE {
                        return Err(format!(
                            "unknown benchmark '{suite}': atlas-app runs only {SUITE} \
                             (other suites: atlas-bench)"
                        ));
                    }
                    o.bench = true;
                }
                "--host-label" => {
                    let label = value("a label such as m1-mac")?;
                    atlas_bench::validate_host_label(&label).map_err(|e| e.to_string())?;
                    o.host_label = Some(label);
                }
                "--out" => o.out = Some(PathBuf::from(value("a folder")?)),
                "--buildings" => {
                    o.buildings = positive(name, &value("a count")?, atlas_bench::MAX_BUILDINGS)?;
                }
                "--frames" => {
                    o.frames = positive(name, &value("a count")?, atlas_bench::MAX_FRAMES)?;
                }
                "--quality" => {
                    let q = value("high, hdr, msaa or low")?;
                    atlas_bench::quality::parse_quality(&q)?;
                    o.quality = Some(q);
                }
                "--seed" => {
                    let seed = value("a decimal or 0x hex number")?;
                    parse_seed(&seed)?;
                    o.seed = Some(seed);
                }
                "--size" => {
                    o.size = atlas_bench::suites::frame::parse_size(&value("WIDTHxHEIGHT")?)?;
                }
                // Shell options: the web map has no native surface, no
                // overlay and no compositing self-test (#13), so they do
                // not apply here.
                "--layout"
                | "--layering"
                | "--overlay-check"
                | "--no-orbit"
                | "--debug-opaque-page" => {
                    return Err(format!(
                        "{name} is an option of the native shell; the web map draws \
                         inside the webview and has no layout or self-test"
                    ));
                }
                _ if arg.starts_with("-psn_") => {}
                _ => return Err(format!("unknown argument: {arg}")),
            }
        }
        if webmap && o.bench {
            return Err("use either --webmap or --bench webmap-frame".into());
        }
        if !webmap && !o.bench {
            return Err("web map options need --webmap or --bench webmap-frame".into());
        }
        if o.bench && o.host_label.is_none() {
            return Err("--bench webmap-frame needs --host-label <label>".into());
        }
        if !o.bench && (o.host_label.is_some() || o.out.is_some()) {
            return Err("--host-label and --out are for --bench webmap-frame".into());
        }
        Ok(o)
    }

    /// The settings the page reads, as a script run before the page loads.
    #[must_use]
    pub fn init_script(&self) -> String {
        let config = serde_json::json!({
            "bench": self.bench,
            "buildings": self.buildings,
            "seed": self.seed.clone().unwrap_or_default(),
            "frames": self.frames,
            "width": self.size.0,
            "height": self.size.1,
            "quality": self.quality.clone().unwrap_or_default(),
        });
        format!("window.__ATLAS_WEBMAP__ = Object.freeze({config});")
    }
}

fn positive(name: &str, v: &str, max: u32) -> Result<u32, String> {
    match v.parse::<u32>() {
        Ok(n) if (1..=max).contains(&n) => Ok(n),
        Ok(_) => Err(format!("{name} must be 1 to {max}, got '{v}'")),
        Err(_) => Err(format!("{name} needs a whole number above 0, got '{v}'")),
    }
}

/// The policy with `'wasm-unsafe-eval'` added to `script-src` (WebAssembly
/// compilation; no JavaScript `eval`). A missing `script-src` is created
/// from `'self'`, which is what it falls back to under `default-src 'self'`.
#[must_use]
pub fn allow_wasm(csp: &str) -> String {
    let mut found = false;
    let mut parts: Vec<String> = csp
        .split(';')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            if d.split_whitespace().next() == Some("script-src") {
                found = true;
                if d.split_whitespace().any(|s| s == "'wasm-unsafe-eval'") {
                    d.to_owned()
                } else {
                    format!("{d} 'wasm-unsafe-eval'")
                }
            } else {
                d.to_owned()
            }
        })
        .collect();
    if !found {
        parts.push("script-src 'self' 'wasm-unsafe-eval'".to_owned());
    }
    parts.join("; ")
}

/// `docs/reports/m0` under the workspace root containing `start`, if any.
fn default_out(start: &Path) -> PathBuf {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file()
            && dir.join("crates").is_dir()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("[workspace]"))
        {
            return dir.join("docs/reports/m0");
        }
    }
    PathBuf::from(".")
}

/// Shared with the report command.
struct BenchState {
    options: WebmapOptions,
    out: PathBuf,
    /// Set once a report was written, so a second message is ignored.
    done: Mutex<bool>,
    /// Exit code chosen by the report command; -1 until results arrived.
    code: std::sync::Arc<std::sync::atomic::AtomicI32>,
    /// Marked by the page's first command; see [`crate::pagewatch`].
    watch: std::sync::Arc<PageWatch>,
}

/// The page's first command: it loaded and its script runs.
#[tauri::command]
fn webmap_started(state: tauri::State<'_, BenchState>) {
    state.watch.contact();
}

/// Receives the page's results, writes the report and the CSV, and exits.
#[tauri::command]
fn webmap_report(
    app: tauri::AppHandle,
    state: tauri::State<'_, BenchState>,
    result: serde_json::Value,
) -> Result<(), String> {
    finish(&app, &state, result);
    Ok(())
}

/// Writes the report once and exits with its code. A second call is ignored.
fn finish(app: &tauri::AppHandle, state: &BenchState, result: serde_json::Value) {
    if !state.options.bench {
        return;
    }
    {
        let mut done = state.done.lock().unwrap_or_else(|e| e.into_inner());
        if *done {
            return;
        }
        *done = true;
    }
    let code = match write_report(app, state, result) {
        Ok(ok) => i32::from(!ok),
        Err(e) => {
            eprintln!("atlas-app: {e}");
            1
        }
    };
    state.code.store(code, std::sync::atomic::Ordering::Relaxed);
    app.exit(code);
}

/// The result sent in place of the page's when it never started.
fn no_page_result(message: &str) -> serde_json::Value {
    serde_json::json!({ "version": RESULT_VERSION, "error": message })
}

/// Writes the files. `Ok(false)` when the run did not complete or flew a
/// different path (the files are still written).
fn write_report(
    app: &tauri::AppHandle,
    state: &BenchState,
    raw: serde_json::Value,
) -> Result<bool, String> {
    let result: WebmapResult =
        serde_json::from_value(raw).map_err(|e| format!("bad result from the page: {e}"))?;
    check_shape(&result, &state.options)?;
    if result.version != RESULT_VERSION {
        return Err(format!(
            "the page sent result version {}, expected {RESULT_VERSION}: rebuild ui/",
            result.version
        ));
    }
    let label = state.options.host_label.as_deref().unwrap_or_default();
    let ctx = Context::new(label).map_err(|e| e.to_string())?;
    let window = app.get_webview_window(WINDOW);
    let host = WebmapHost {
        webview_kind: webmap::webview_kind(std::env::consts::OS).to_owned(),
        webview_version: tauri::webview_version().unwrap_or_else(|_| "unknown".into()),
        requested_size: state.options.size,
        window_inner: window
            .as_ref()
            .and_then(|w| w.inner_size().ok())
            .map(|s| (s.width, s.height)),
        scale_factor: window.as_ref().and_then(|w| w.scale_factor().ok()),
        native_path_hash: result.facts.as_ref().map(|f| {
            atlas_scene::path_hash(&atlas_scene::poses((f.extent_w, f.extent_h), f.frames))
        }),
    };
    let report = build_report(&ctx, &host, &result);
    let path = report.write(&state.out).map_err(|e| format!("{e:#}"))?;
    let csv = state.out.join(format!("{label}-{SUITE}-times.csv"));
    std::fs::write(&csv, frame_csv(&result))
        .map_err(|e| format!("writing {}: {e}", csv.display()))?;
    for m in &report.measurements {
        let tag = match m.verdict {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::NoBudget => "----",
            Verdict::Inconclusive => "INCONCLUSIVE",
        };
        println!("{tag} {} = {:.3} {}", m.id, m.value, m.unit);
    }
    println!("backend: {}", result.backend);
    println!("wrote {}", path.display());
    println!("wrote {}", csv.display());
    let mut ok = true;
    if let Some(e) = &result.error {
        eprintln!("atlas-app: the web map failed: {e}");
        ok = false;
    }
    if webmap::path_matches(&result, &host) == Some(false) {
        eprintln!("atlas-app: PATH MISMATCH between the page and the native path");
        ok = false;
    }
    Ok(ok)
}

/// Rejects results that cannot come from this run before anything is
/// written: one sample per requested frame at most, and run facts that
/// match the request.
fn check_shape(result: &WebmapResult, options: &WebmapOptions) -> Result<(), String> {
    if result.samples.len() > options.frames as usize {
        return Err(format!(
            "the page sent {} samples for a run of {} frames",
            result.samples.len(),
            options.frames
        ));
    }
    if let Some(f) = &result.facts
        && (f.frames != options.frames || f.buildings != options.buildings)
    {
        return Err(format!(
            "the page ran {} buildings and {} frames; {} and {} were requested",
            f.buildings, f.frames, options.buildings, options.frames
        ));
    }
    if let Some(f) = &result.facts {
        let want_seed = match options.seed.as_deref() {
            None => atlas_layout::SyntheticParams::default().seed,
            Some(s) => parse_seed(s)?,
        };
        if parse_hex(&f.seed) != Some(want_seed) {
            return Err(format!(
                "the page used seed {}; {want_seed:#018x} was requested",
                f.seed
            ));
        }
        if (f.surface_w, f.surface_h) != options.size {
            return Err(format!(
                "the page's canvas is {}x{}; {}x{} was requested",
                f.surface_w, f.surface_h, options.size.0, options.size.1
            ));
        }
    }
    let text = |s: &str| s.len() <= 4096;
    let ok = text(&result.backend)
        && result.error.as_deref().is_none_or(text)
        && text(&result.webview.user_agent)
        && result.facts.as_ref().is_none_or(|f| {
            [&f.seed, &f.path_hash, &f.surface_format, &f.present_mode]
                .iter()
                .all(|s| text(s))
        })
        && result.adapter.as_ref().is_none_or(|a| {
            [
                &a.name,
                &a.device_type,
                &a.backend,
                &a.driver,
                &a.driver_info,
            ]
            .iter()
            .all(|s| text(s))
        });
    if !ok {
        return Err("the page sent an overlong text field".into());
    }
    Ok(())
}

/// Decimal, or hexadecimal with a `0x` prefix (as `--seed` takes it).
fn parse_seed(s: &str) -> Result<u64, String> {
    let t = s.trim().replace('_', "");
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => t.parse(),
    }
    .map_err(|_| format!("invalid seed {s:?}: use a decimal or 0x hex number"))
}

fn parse_hex(s: &str) -> Option<u64> {
    u64::from_str_radix(s.strip_prefix("0x")?, 16).ok()
}

/// Runs the web map. Returns the process exit code.
pub fn run(options: WebmapOptions) -> i32 {
    let mut context = crate::context();
    // WebAssembly needs 'wasm-unsafe-eval'; added for this mode only, so the
    // default shell keeps the policy in tauri.conf.json unchanged.
    let security = &mut context.config_mut().app.security;
    for csp in [&mut security.csp, &mut security.dev_csp]
        .into_iter()
        .flatten()
    {
        *csp = tauri::utils::config::Csp::Policy(allow_wasm(&csp.to_string()));
    }

    let out = options.out.clone().unwrap_or_else(|| {
        std::env::current_dir().map_or_else(|_| PathBuf::from("."), |d| default_out(&d))
    });
    let bench = options.bench;
    if bench && let Err(e) = atlas_bench::ensure_writable_dir(&out) {
        eprintln!("atlas-app: {e:#}");
        return 1;
    }
    let code = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(-1));
    let watch = Arc::new(PageWatch::default());
    let state = BenchState {
        options: options.clone(),
        out,
        done: Mutex::new(false),
        code: code.clone(),
        watch: watch.clone(),
    };
    let app = tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![webmap_report, webmap_started])
        .setup(move |app| {
            let (w, h) = options.size;
            let window =
                WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("webmap.html".into()))
                    .title("Atlas web map (M0 comparison)")
                    .initialization_script(options.init_script())
                    .resizable(true)
                    .build()?;
            // The canvas is w by h device pixels; size the window to match in
            // physical pixels (decision 0002).
            window.set_size(tauri::PhysicalSize::new(w, h))?;
            Ok(())
        })
        .build(context);
    let app = match app {
        Ok(app) => app,
        Err(e) => {
            eprintln!("atlas-app: could not start Tauri: {e}");
            return 1;
        }
    };
    if bench {
        let handle = app.handle().clone();
        let expiry = app.handle().clone();
        let message = no_contact_message("web map");
        if let Err(e) = watch.spawn(PAGE_CONTACT_DEADLINE, move || {
            eprintln!("atlas-app: {message}");
            let state = expiry.state::<BenchState>();
            finish(&expiry, &state, no_page_result(&message));
        }) {
            eprintln!("atlas-app: no page watch thread: {e}");
        }
        let spawned = std::thread::Builder::new()
            .name("atlas-webmap-watchdog".into())
            .spawn(move || {
                std::thread::sleep(WATCHDOG);
                eprintln!(
                    "atlas-app: the web map sent no results within {} minutes; giving up",
                    WATCHDOG.as_secs() / 60
                );
                handle.exit(1);
            });
        if let Err(e) = spawned {
            eprintln!("atlas-app: no watchdog thread: {e}");
        }
    }
    app.run(|_, _| {});
    match code.load(std::sync::atomic::Ordering::Relaxed) {
        // View mode: closing the window is the normal end.
        -1 if !bench => 0,
        -1 => {
            eprintln!("atlas-app: the window closed before the web map sent results; no report");
            1
        }
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<WebmapOptions, String> {
        WebmapOptions::parse(args)
    }

    #[test]
    fn wanted_only_for_web_map_flags() {
        assert!(WebmapOptions::wanted(&["--webmap"]));
        assert!(WebmapOptions::wanted(&["--bench", "webmap-frame"]));
        assert!(WebmapOptions::wanted(&["--bench=webmap-frame"]));
        assert!(!WebmapOptions::wanted::<&str>(&[]));
        assert!(!WebmapOptions::wanted(&["--overlay-check", "--no-orbit"]));
        // Other shell benchmarks (#14) are not claimed.
        assert!(!WebmapOptions::wanted(&["--bench", "shell-frame"]));
        assert!(!WebmapOptions::wanted(&["--bench=shell-frame"]));
        assert!(parse(&["--webmap=x"]).is_err());
        for shell_only in ["--layout", "--overlay-check", "--layering", "--no-orbit"] {
            let e = parse(&["--webmap", shell_only, "docked"]).unwrap_err();
            assert!(e.contains("native shell"), "{e}");
        }
        assert_eq!(parse(&["--webmap", "--help"]), Err("help".into()));
    }

    #[test]
    fn bench_needs_a_valid_label() {
        let o = parse(&["--bench", "webmap-frame", "--host-label", "m1-mac"]).unwrap();
        assert!(o.bench);
        assert_eq!(o.host_label.as_deref(), Some("m1-mac"));
        assert_eq!(o.size, (2560, 1440));
        assert_eq!((o.buildings, o.frames), (1_000_000, 3_600));
        assert!(parse(&["--bench", "webmap-frame"]).is_err());
        assert!(parse(&["--bench", "webmap-frame", "--host-label", "Bad Label"]).is_err());
        assert!(parse(&["--bench", "frame", "--host-label", "x"]).is_err());
    }

    #[test]
    fn quality_option_reaches_the_page() {
        let o = parse(&["--webmap", "--quality", "low"]).unwrap();
        assert_eq!(o.quality.as_deref(), Some("low"));
        assert!(o.init_script().contains("\"quality\":\"low\""));
        let d = parse(&["--webmap"]).unwrap();
        assert_eq!(d.quality, None);
        assert!(d.init_script().contains("\"quality\":\"\""));
        let e = parse(&["--webmap", "--quality", "ultra"]).unwrap_err();
        assert!(e.contains("high, hdr, msaa or low"), "{e}");
        assert!(parse(&["--webmap", "--quality"]).is_err());
    }

    #[test]
    fn run_options() {
        let o = parse(&[
            "--webmap",
            "--buildings=20000",
            "--frames",
            "60",
            "--seed",
            "0x2a",
            "--size",
            "640x360",
        ])
        .unwrap();
        assert!(!o.bench);
        assert_eq!((o.buildings, o.frames, o.size), (20_000, 60, (640, 360)));
        assert_eq!(o.seed.as_deref(), Some("0x2a"));
        for bad in [
            &["--webmap", "--frames", "0"][..],
            &["--webmap", "--size", "0x10"],
            &["--webmap", "--buildings"],
            &["--webmap", "--bench", "webmap-frame", "--host-label", "a"],
            &["--webmap", "--host-label", "a"],
            &["--webmap", "--layering", "child"],
            &["--buildings", "5"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn two_bench_flags_and_huge_counts_are_refused() {
        let e = parse(&[
            "--bench",
            "webmap-frame",
            "--bench",
            "webmap-frame",
            "--host-label",
            "a",
        ])
        .unwrap_err();
        assert!(e.contains("twice"), "{e}");
        for args in [
            ["--webmap", "--buildings", "4294967295"],
            ["--webmap", "--buildings", "100000001"],
            ["--webmap", "--frames", "10000001"],
        ] {
            let e = parse(&args).unwrap_err();
            assert!(e.contains(" to 1"), "{args:?}: {e}");
        }
        assert!(
            parse(&[
                "--webmap",
                "--buildings",
                "100000000",
                "--frames",
                "10000000"
            ])
            .is_ok()
        );
    }

    #[test]
    fn init_script_carries_the_settings() {
        let o = parse(&["--webmap", "--frames", "60"]).unwrap();
        let s = o.init_script();
        assert!(s.starts_with("window.__ATLAS_WEBMAP__ = Object.freeze({"));
        assert!(
            s.contains(r#""frames":60"#) && s.contains(r#""bench":false"#),
            "{s}"
        );
        assert!(
            s.contains(r#""width":2560"#) && s.contains(r#""height":1440"#),
            "{s}"
        );
    }

    #[test]
    fn no_page_result_is_a_valid_error_result() {
        let v = no_page_result("did not start");
        let r: WebmapResult = serde_json::from_value(v).unwrap();
        assert_eq!(r.version, RESULT_VERSION);
        assert_eq!(r.error.as_deref(), Some("did not start"));
        assert!(check_shape(&r, &WebmapOptions::default()).is_ok());
    }

    #[test]
    fn result_shape_is_checked() {
        let o = parse(&[
            "--bench",
            "webmap-frame",
            "--host-label",
            "a",
            "--frames",
            "2",
        ])
        .unwrap();
        let mut r = WebmapResult {
            version: RESULT_VERSION,
            samples: vec![Default::default(); 2],
            ..WebmapResult::default()
        };
        assert!(check_shape(&r, &o).is_ok());
        r.samples.push(Default::default());
        assert!(check_shape(&r, &o).is_err());
        r.samples.pop();
        r.facts = Some(webmap::WebFacts {
            frames: 2,
            buildings: 5,
            seed: format!("{:#018x}", atlas_layout::SyntheticParams::default().seed),
            surface_w: 2560,
            surface_h: 1440,
            ..Default::default()
        });
        assert!(check_shape(&r, &o).is_err());
        r.facts.as_mut().unwrap().buildings = 1_000_000;
        assert!(check_shape(&r, &o).is_ok());
        r.facts.as_mut().unwrap().seed = "0x0000000000000001".into();
        assert!(check_shape(&r, &o).is_err(), "seed");
        r.facts.as_mut().unwrap().seed =
            format!("{:#018x}", atlas_layout::SyntheticParams::default().seed);
        r.facts.as_mut().unwrap().surface_w = 640;
        assert!(check_shape(&r, &o).is_err(), "size");
        r.facts.as_mut().unwrap().surface_w = 2560;
        r.backend = "x".repeat(5000);
        assert!(check_shape(&r, &o).is_err());
    }

    #[test]
    fn csp_gains_wasm_eval_only() {
        assert_eq!(
            allow_wasm("default-src 'self'; object-src 'none'"),
            "default-src 'self'; object-src 'none'; script-src 'self' 'wasm-unsafe-eval'"
        );
        assert_eq!(
            allow_wasm("default-src 'self'; script-src 'self'"),
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"
        );
        let twice = allow_wasm(&allow_wasm("default-src 'self'"));
        assert_eq!(twice.matches("wasm-unsafe-eval").count(), 1);
        assert!(!allow_wasm("default-src 'self'").contains("'unsafe-eval'"));
    }
}
