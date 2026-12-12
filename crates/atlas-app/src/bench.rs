//! `atlas-app --bench shell-frame` (story #14): the scripted camera path of
//! `atlas-bench frame` flown inside the shell, with the transparent web layer
//! on top of the map, so the cost of the overlay shows beside the
//! bare-renderer numbers (decision 0003: the gate number is the bare
//! renderer; nothing here is gated).
//!
//! Two passes over the path, each one warm-up pass and one measured pass:
//! the web layer idle (the sample panels of #11 showing), then with one panel
//! animating continuously. The path, the per-frame loop, the statistics and
//! the report come from `atlas-bench` and are reused, not copied.
//!
//! Always the overlay layout with vsync off: the layout is forced, so the
//! compositing self-test of #13 never runs and its solid-colour frames cannot
//! fall inside a measured pass.
//!
//! Everything that needs no window is here and unit-tested: argument
//! parsing, the order of the passes and what a skipped frame means. The
//! Tauri glue lives in `shell.rs`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use atlas_bench::suites::frame::gate::{GATE_BUILDINGS, GATE_SIZE, Outcome};
use atlas_bench::suites::frame::shell::{self, PassOutcome, ShellRun, Webview};
use atlas_bench::suites::frame::{Pass, Step, adapter_of, cameras, path_hash_of, reload_map};
use atlas_bench::{Context, default_out};
use atlas_layout::SyntheticParams;
use atlas_render::synthetic::synthetic_scene;
use atlas_render::{FrameSkip, MapRenderer, Renderer};
use atlas_scene::{DEFAULT_FRAMES, DiffBatch};

use crate::args::{BenchKind, Options};

/// The window size the bench asks for, in physical pixels (decision 0002).
pub const REQUESTED_SIZE: (u32, u32) = GATE_SIZE;

/// What `--bench shell-frame` was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchArgs {
    pub host_label: String,
    pub buildings: u32,
    pub seed: u64,
    pub frames: u32,
    /// `--quality`; `None` is the renderer's default.
    pub quality: Option<atlas_render::RenderQuality>,
    /// Report folder; `None` means `docs/reports/m0` in the workspace.
    pub out: Option<PathBuf>,
}

impl BenchArgs {
    /// The settings of `--bench shell-frame`, with defaults applied.
    /// `None` for any other command line. [`Options::parse`] has already
    /// refused every bad combination.
    #[must_use]
    pub fn from_options(options: &Options) -> Option<Self> {
        if options.bench != Some(BenchKind::ShellFrame) {
            return None;
        }
        Some(Self {
            host_label: options.host_label.clone()?,
            buildings: options.buildings.unwrap_or(GATE_BUILDINGS),
            seed: options.seed.unwrap_or(SyntheticParams::default().seed),
            frames: options.frames.unwrap_or(DEFAULT_FRAMES),
            quality: options.quality,
            out: options.out.clone(),
        })
    }
}

/// The city and everything that does not need a window, built before Tauri
/// starts so none of it can fall inside a frame time.
pub struct Prepared {
    pub args: BenchArgs,
    pub context: Context,
    /// The scene worker's batches for the city, applied to the shell's map
    /// when the capture starts.
    batches: Vec<DiffBatch>,
    extent: (u32, u32),
    generate_s: f64,
    build_s: f64,
    synthetic: Vec<(String, String)>,
    path_hash: u64,
}

impl Prepared {
    /// The report's context (label, commit).
    #[must_use]
    pub fn context(&self) -> &Context {
        &self.context
    }

    /// The report folder asked for, if any.
    #[must_use]
    pub fn out(&self) -> Option<&PathBuf> {
        self.args.out.as_ref()
    }

    /// The city's extent in cells.
    #[must_use]
    pub fn extent(&self) -> (u32, u32) {
        self.extent
    }

    /// Loads the city into the shell's `map`, replacing what it held, and
    /// lets go of the batches.
    ///
    /// # Errors
    /// The map refused a scene batch.
    pub fn load_into(&mut self, map: &mut MapRenderer) -> Result<(), String> {
        let batches = std::mem::take(&mut self.batches);
        reload_map(map, &batches)
    }
}

/// Generates the city and builds the scene.
pub fn prepare(args: BenchArgs) -> Result<Prepared, String> {
    let context = Context::new(&args.host_label).map_err(|e| e.to_string())?;
    let params = SyntheticParams {
        buildings: args.buildings,
        seed: args.seed,
        ..SyntheticParams::default()
    };
    eprintln!("atlas bench: generating {} buildings", args.buildings);
    let built = synthetic_scene(args.buildings, args.seed);
    let path_hash = path_hash_of(built.extent, args.frames);
    Ok(Prepared {
        context,
        batches: built.batches,
        extent: built.extent,
        generate_s: built.generate_ms / 1e3,
        build_s: built.build_ms / 1e3,
        synthetic: params.describe(),
        path_hash,
        args,
    })
}

/// A run that never measured: the renderer did not start, so both passes are
/// recorded as not measured, with `why`.
#[must_use]
pub fn unmeasured(prepared: &Prepared, layering: &str, why: &str) -> ShellRun {
    let a = &prepared.args;
    ShellRun {
        buildings: a.buildings,
        seed: a.seed,
        requested: REQUESTED_SIZE,
        frames: a.frames,
        extent: prepared.extent,
        path_hash: prepared.path_hash,
        synthetic: prepared.synthetic.clone(),
        city_generate_s: prepared.generate_s,
        scene_build_s: prepared.build_s,
        adapter: None,
        render: None,
        present_mode: None,
        surface: None,
        scale_factor: None,
        borderless: false,
        webview: webview_facts(tauri::webview_version().ok()),
        layering: layering.to_owned(),
        notes: Vec::new(),
        idle: Some(Outcome::Aborted(why.to_owned())),
        busy_ui: Some(Outcome::Aborted(why.to_owned())),
    }
}

/// Whether both passes were measured. A report written for a run that was
/// aborted (window closed, page never loaded, hidden window) carries the
/// reason, but the run itself failed.
#[must_use]
pub fn completed(run: &ShellRun) -> bool {
    [&run.idle, &run.busy_ui]
        .into_iter()
        .all(|p| matches!(p, Some(Outcome::Measured(_))))
}

/// Writes `<label>-shell-frame.json` and `<label>-shell-frame-times.csv`,
/// prints the measurements and returns the process exit code: 0 when the
/// files were written and both passes were measured, 1 when they could not
/// be written or a pass was not measured (the report says why, and a line on
/// stderr repeats it).
pub fn write_report(ctx: &Context, run: &ShellRun, out: Option<&PathBuf>) -> i32 {
    let report = shell::build_report(ctx, run);
    let dir = out.cloned().unwrap_or_else(|| {
        std::env::current_dir()
            .map(|d| default_out(&d))
            .unwrap_or_else(|_| PathBuf::from("."))
    });
    for m in &report.measurements {
        println!("---- {} = {:.3} {}", m.id, m.value, m.unit);
    }
    let written = report
        .write(&dir)
        .map_err(|e| format!("{e:#}"))
        .and_then(|path| {
            println!("wrote {}", path.display());
            let csv = dir.join(format!("{}-{}-times.csv", ctx.host_label, shell::SUITE));
            std::fs::write(&csv, shell::frame_csv(run))
                .map_err(|e| format!("writing {}: {e}", csv.display()))?;
            println!("wrote {}", csv.display());
            Ok(())
        });
    match written {
        Ok(()) if completed(run) => 0,
        Ok(()) => {
            eprintln!(
                "atlas-app: the run did not complete: a pass was not measured (see the report's \
                 notes); exit 1"
            );
            1
        }
        Err(e) => {
            eprintln!("atlas-app: could not write the report: {e}");
            1
        }
    }
}

/// What the shell knows about the window and web layer once they exist.
pub struct SurfaceFacts {
    pub scale_factor: Option<f64>,
    pub layering: &'static str,
    pub notes: Vec<String>,
}

/// What the shell does after a frame.
pub enum Action {
    Continue,
    /// Tell the page to animate one panel, then carry on.
    StartBusyPage,
    /// The capture is over: write this report and exit.
    Finished(Box<ShellRun>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    Busy,
}

/// The two passes, driven one frame at a time from the shell's render loop.
pub struct Driver {
    prepared: Prepared,
    pass: Pass,
    stage: Stage,
    size: (u32, u32),
    run: ShellRun,
    started: Instant,
    borderless_tried: bool,
}

/// How long the window gets to reach the requested size before a window
/// without decorations is tried. Resizing is asynchronous on some systems.
pub const SIZE_PATIENCE: Duration = Duration::from_millis(1500);

/// Whether the window has stayed short of `want` for `patience`, before
/// measuring, and no borderless try was made yet.
#[must_use]
pub fn wants_borderless(
    size: (u32, u32),
    want: (u32, u32),
    measuring: bool,
    tried: bool,
    waited: Duration,
) -> bool {
    !measuring && !tried && size != want && waited >= SIZE_PATIENCE
}

/// What a frame the renderer skipped means for the run.
#[derive(Debug, PartialEq, Eq)]
pub enum SkipVerdict {
    /// Draw the frame again; nothing is lost yet.
    Retry,
    /// The run cannot be trusted: stop with this reason.
    Abort(String),
}

/// A hidden or minimised window gives no honest frames; a surface that has
/// to be reconfigured is fine before measuring and a failure during it.
#[must_use]
pub fn judge_skip(skip: FrameSkip, measuring: bool) -> SkipVerdict {
    match skip {
        FrameSkip::Occluded | FrameSkip::ZeroSize => SkipVerdict::Abort(format!(
            "the surface reported {skip:?}: the window is hidden or minimised; no frames are \
             recorded from a hidden window"
        )),
        FrameSkip::Reconfigured | FrameSkip::Recreated | FrameSkip::Timeout if !measuring => {
            SkipVerdict::Retry
        }
        other => SkipVerdict::Abort(format!(
            "the surface skipped a frame ({other:?}) during the run"
        )),
    }
}

/// What the web layer is on this system.
#[must_use]
pub fn webview_facts(version: Option<String>) -> Webview {
    let kind = if cfg!(target_os = "macos") {
        "WKWebView"
    } else if cfg!(target_os = "windows") {
        "WebView2"
    } else {
        "WebKitGTK"
    };
    Webview {
        kind: kind.to_owned(),
        version,
    }
}

impl Driver {
    /// Starts the idle pass at the renderer's surface size. The city must
    /// be in the shell's map already ([`Prepared::load_into`]).
    pub fn new(
        prepared: Prepared,
        renderer: &Renderer,
        facts: SurfaceFacts,
        webview: Webview,
    ) -> Self {
        let surface = renderer.size();
        let size = (surface.width, surface.height);
        let pass = Pass::new(cameras(prepared.extent, size, prepared.args.frames), false);
        let present = renderer
            .present_mode()
            .map_or_else(|| "unknown".to_owned(), |m| format!("{m:?}"));
        let args = &prepared.args;
        let notes = facts.notes;
        let run = ShellRun {
            buildings: args.buildings,
            seed: args.seed,
            requested: GATE_SIZE,
            frames: args.frames,
            extent: prepared.extent,
            path_hash: prepared.path_hash,
            synthetic: prepared.synthetic.clone(),
            city_generate_s: prepared.generate_s,
            scene_build_s: prepared.build_s,
            adapter: Some(adapter_of(renderer.adapter_info())),
            render: Some(atlas_bench::quality::render_info(renderer, args.quality)),
            present_mode: Some(present),
            surface: Some(size),
            scale_factor: facts.scale_factor,
            borderless: false,
            webview,
            layering: facts.layering.to_owned(),
            notes,
            idle: None,
            busy_ui: None,
        };
        Self {
            prepared,
            pass,
            stage: Stage::Idle,
            size,
            run,
            started: Instant::now(),
            borderless_tried: false,
        }
    }

    /// The report's context (label, commit).
    #[must_use]
    pub fn context(&self) -> &Context {
        &self.prepared.context
    }

    /// True once, when the decorated window has not reached the requested
    /// size in time and the shell should try a borderless one (as the
    /// `frame` suite does). The caller then calls [`Driver::note_borderless`].
    pub fn wants_borderless(&mut self) -> bool {
        let due = wants_borderless(
            self.size,
            REQUESTED_SIZE,
            self.pass.measuring(),
            self.borderless_tried,
            self.started.elapsed(),
        );
        self.borderless_tried |= due;
        due
    }

    /// Records that the window was made borderless to get its size.
    pub fn note_borderless(&mut self) {
        self.run.borderless = true;
        self.run.notes.push(format!(
            "The decorated window had {}x{} physical pixels after {} ms, not the requested \
             {}x{}; a borderless window was tried.",
            self.size.0,
            self.size.1,
            SIZE_PATIENCE.as_millis(),
            REQUESTED_SIZE.0,
            REQUESTED_SIZE.1
        ));
    }

    /// The report folder asked for, if any.
    #[must_use]
    pub fn out(&self) -> Option<&PathBuf> {
        self.prepared.args.out.as_ref()
    }

    fn cameras(&self, size: (u32, u32)) -> Vec<atlas_render::MapCamera> {
        cameras(self.prepared.extent, size, self.prepared.args.frames)
    }

    fn outcome(&mut self, outcome: PassOutcome) {
        match self.stage {
            Stage::Idle => self.run.idle = Some(outcome),
            Stage::Busy => self.run.busy_ui = Some(outcome),
        }
    }

    fn finished(&mut self) -> Action {
        Action::Finished(Box::new(self.run.clone()))
    }

    /// Ends the capture early: the pass in progress is recorded as not
    /// measured, with `why`.
    pub fn abort(&mut self, why: String) -> Action {
        eprintln!("atlas bench: {why}");
        if self.stage == Stage::Idle {
            // The busy pass will not run: say why, not just that it did not.
            self.run.busy_ui = Some(Outcome::Aborted(format!(
                "not made: the idle pass ended first ({why})"
            )));
        }
        self.outcome(Outcome::Aborted(why));
        self.finished()
    }

    /// The window changed size. Before measuring, the pass restarts at the
    /// new size and says so; during measuring the pass is abandoned.
    pub fn resized(&mut self, map: &MapRenderer) -> Option<Action> {
        let s = map.renderer().size();
        let size = (s.width, s.height);
        if size == self.size || size.0 == 0 || size.1 == 0 {
            return None;
        }
        if self.pass.measuring() {
            return Some(self.abort(format!(
                "the window was resized to {}x{} physical pixels during the run",
                size.0, size.1
            )));
        }
        self.size = size;
        self.pass.restart(self.cameras(size));
        self.run.surface = Some(size);
        self.run.notes.push(format!(
            "The window was resized to {}x{} physical pixels before measuring; the pass was \
             restarted at that size.",
            size.0, size.1
        ));
        eprintln!(
            "atlas bench: resized to {}x{} before measuring; warming up again",
            size.0, size.1
        );
        None
    }

    /// Draws the next frame of the path. `before_present` runs just before
    /// the frame is presented.
    pub fn frame(&mut self, map: &mut MapRenderer, before_present: impl FnOnce()) -> Action {
        match self.pass.step(map, before_present) {
            Step::Drawn => Action::Continue,
            Step::Skipped(skip) => match judge_skip(skip, self.pass.measuring()) {
                SkipVerdict::Retry => Action::Continue,
                SkipVerdict::Abort(why) => self.abort(why),
            },
            Step::Failed(e) => self.abort(e),
            Step::Done => {
                let samples = self.pass.take_samples();
                self.outcome(Outcome::Measured(samples));
                match self.stage {
                    Stage::Idle => {
                        eprintln!("atlas bench: idle web layer done; now one panel animating");
                        self.stage = Stage::Busy;
                        // The warm-up pass that follows runs with the
                        // animation already on, so it also settles it.
                        let cameras = self.cameras(self.size);
                        self.pass.restart(cameras);
                        Action::StartBusyPage
                    }
                    Stage::Busy => self.finished(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(args: &[&str]) -> BenchArgs {
        let o = Options::parse(args.iter().copied()).unwrap();
        BenchArgs::from_options(&o).expect("a shell-frame bench")
    }

    #[test]
    fn defaults_are_the_gate_city_and_path() {
        let b = bench(&["--bench", "shell-frame", "--host-label", "m1-mac"]);
        assert_eq!(b.host_label, "m1-mac");
        assert_eq!(b.buildings, 1_000_000);
        assert_eq!(b.seed, SyntheticParams::default().seed);
        assert_eq!(b.frames, 3_600);
        assert_eq!(b.quality, None, "the renderer's default");
        assert_eq!(b.out, None);
    }

    #[test]
    fn quality_reaches_the_shell_bench_and_bad_use_is_refused() {
        use atlas_render::RenderQuality;
        let with = |q: &str| {
            bench(&[
                "--bench",
                "shell-frame",
                "--host-label",
                "m",
                "--quality",
                q,
            ])
        };
        assert_eq!(with("low").quality, Some(RenderQuality::LOW));
        assert_eq!(with("high").quality, Some(RenderQuality::HIGH));
        let bad = |extra: &[&str]| {
            let mut a = vec!["--host-label", "m", "--quality", "low"];
            a.extend_from_slice(extra);
            Options::parse(a).unwrap_err()
        };
        assert!(bad(&["--bench", "input"]).contains("--quality"));
        assert!(bad(&[]).contains("--quality"));
        let e = Options::parse([
            "--bench",
            "shell-frame",
            "--host-label",
            "m",
            "--quality",
            "ultra",
        ])
        .unwrap_err();
        assert!(e.contains("high, hdr, msaa or low"), "{e}");
    }

    #[test]
    fn every_flag_reaches_the_bench() {
        let b = bench(&[
            "--bench",
            "shell-frame",
            "--host-label",
            "win-6700xt",
            "--buildings",
            "2000",
            "--seed",
            "0x2a",
            "--frames",
            "120",
            "--out",
            "reports",
            "--layering",
            "content",
        ]);
        assert_eq!(b.host_label, "win-6700xt");
        assert_eq!((b.buildings, b.seed, b.frames), (2000, 42, 120));
        assert_eq!(b.out, Some(PathBuf::from("reports")));
    }

    #[test]
    fn other_command_lines_have_no_shell_frame_bench() {
        let none = Options::parse(["--overlay-check"]).unwrap();
        assert_eq!(BenchArgs::from_options(&none), None);
        let input = Options::parse(["--bench", "input", "--host-label", "a"]).unwrap();
        assert_eq!(BenchArgs::from_options(&input), None);
    }

    #[test]
    fn skipped_frames_are_judged_by_phase() {
        assert_eq!(
            judge_skip(FrameSkip::Reconfigured, false),
            SkipVerdict::Retry
        );
        assert_eq!(judge_skip(FrameSkip::Timeout, false), SkipVerdict::Retry);
        for skip in [FrameSkip::Occluded, FrameSkip::ZeroSize] {
            for measuring in [false, true] {
                assert!(matches!(judge_skip(skip, measuring), SkipVerdict::Abort(_)));
            }
        }
        assert!(matches!(
            judge_skip(FrameSkip::Reconfigured, true),
            SkipVerdict::Abort(_)
        ));
        assert!(matches!(
            judge_skip(FrameSkip::SurfaceLost, false),
            SkipVerdict::Abort(_)
        ));
    }

    #[test]
    fn borderless_is_tried_once_after_waiting_short_of_the_size() {
        let want = (2560, 1440);
        let short = (1280, 800);
        let late = SIZE_PATIENCE;
        assert!(wants_borderless(short, want, false, false, late));
        assert!(!wants_borderless(short, want, false, false, Duration::ZERO));
        assert!(!wants_borderless(want, want, false, false, late));
        assert!(!wants_borderless(short, want, true, false, late));
        assert!(!wants_borderless(short, want, false, true, late));
    }

    fn run_with(idle: PassOutcome, busy: PassOutcome) -> ShellRun {
        ShellRun {
            buildings: 10,
            seed: 1,
            requested: REQUESTED_SIZE,
            frames: 2,
            extent: (10, 10),
            path_hash: 0,
            synthetic: Vec::new(),
            city_generate_s: 0.0,
            scene_build_s: 0.0,
            adapter: None,
            render: None,
            present_mode: None,
            surface: None,
            scale_factor: None,
            borderless: false,
            webview: webview_facts(None),
            layering: "child".into(),
            notes: Vec::new(),
            idle: Some(idle),
            busy_ui: Some(busy),
        }
    }

    fn measured() -> PassOutcome {
        Outcome::Measured(atlas_bench::suites::frame::gate::Samples::default())
    }

    /// A run stopped early (window closed, page never loaded) still writes
    /// its report, but the process must fail (#46).
    #[test]
    fn an_aborted_run_writes_its_report_and_exits_non_zero() {
        let dir = std::env::temp_dir().join(format!("atlas-app-shell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = Context::new("test").unwrap();
        let gone = || Outcome::Aborted("the window was closed during the run".into());

        for (idle, busy, code) in [
            (measured(), measured(), 0),
            (gone(), gone(), 1),
            (measured(), gone(), 1),
        ] {
            let run = run_with(idle, busy);
            assert_eq!(completed(&run), code == 0);
            assert_eq!(write_report(&ctx, &run, Some(&dir)), code);
            assert!(
                dir.join("test-shell-frame.json").is_file(),
                "report written"
            );
        }
        // Not written at all is also a failure.
        let file = dir.join("test-shell-frame.json");
        assert_eq!(
            write_report(&ctx, &run_with(measured(), measured()), Some(&file)),
            1
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn webview_kind_names_the_system_component() {
        let w = webview_facts(Some("1.2".into()));
        assert!(["WKWebView", "WebView2", "WebKitGTK"].contains(&w.kind.as_str()));
        assert_eq!(w.version.as_deref(), Some("1.2"));
    }

    /// The shell flies the path of `atlas-bench frame`: the same cameras, at
    /// the surface it really has, and the same hash for the same city.
    #[test]
    fn the_path_is_the_frame_suites() {
        let extent = (1000, 800);
        let size = (2560, 1440);
        let ours = cameras(extent, size, 3_600);
        let theirs = atlas_bench::suites::frame::cameras(extent, size, 3_600);
        assert_eq!(ours.len(), 3_600);
        for (a, b) in ours.iter().zip(&theirs) {
            assert_eq!(a.target, b.target);
            assert_eq!(a.distance, b.distance);
            assert_eq!(a.heading, b.heading);
            assert_eq!(a.tilt, b.tilt);
        }
        let hash = path_hash_of(extent, 3_600);
        assert_eq!(
            hash,
            atlas_scene::path_hash(&atlas_scene::poses(extent, 3_600))
        );
        assert_ne!(hash, path_hash_of(extent, 3_599));
    }
}
