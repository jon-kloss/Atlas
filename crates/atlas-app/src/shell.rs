//! The Tauri glue: window, webviews, renderer, the start-up layout decision
//! and the main-thread render loop.
//!
//! Threads (SDD 18.6, decision 0025): the window, the renderer and every
//! frame's selection, encoding and submit live on the main thread. By
//! default the swap-chain thread ([`crate::surface_thread`]) does only the
//! acquire and present, so the main thread, which receives forwarded input,
//! never waits for the display; `--no-surface-thread` keeps them on the main
//! thread. The state is built in `setup` (main thread), handed to the
//! run-loop callback through a channel and never touched anywhere else. A
//! small timer thread only wakes the event loop; it never renders.
//!
//! Start-up (#13): the layout is forced (`--layout`, `ATLAS_LAYOUT`) or
//! decided by the compositing self-test, which runs after the first frame
//! and never before it. While it runs the map is one solid colour and the
//! page shows one test patch; a capture of the window says whether the page
//! composites over the map. Docked layout replaces the full-window webview
//! with three opaque child webviews around the map (a top bar, the rail
//! column and the inspector column, #128), and the map then takes native
//! pointer and key input (decision 0009).
//!
//! Input in overlay layout (#12): the page's full-window input surface
//! forwards pointer, wheel and key events to `input::InputQueue`, stamped on
//! the main thread and drained at the start of each frame into the camera.
//! The opt-in WebSocket transport reads on its own threads and hands events
//! to the main thread.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use atlas_bench::suites::input::FrameSpan;
use atlas_render::synthetic::{synthetic_scene, synthetic_source};
use atlas_render::{
    AcquiredSurface, FramePacer, FrameSkip, FrameStats, MapCamera, MapRenderer, PhysicalSize,
    PresentModePref, RenderQuality, RenderTarget, Renderer, RendererOptions, SurfaceLink,
};
use tauri::utils::config::{Csp, WindowConfig};
use tauri::webview::{Color, PageLoadEvent, PageLoadPayload, WebviewBuilder};
use tauri::window::WindowBuilder;
use tauri::{Manager, RunEvent, Webview, WebviewWindowBuilder, Window, WindowEvent, Wry};

use crate::args::{InputPresentMode, Layering, Options};
use crate::bench::{self, Action, BenchArgs, Driver, Prepared, SurfaceFacts};
use crate::input::bench::{BENCH_BUILDINGS, Bench, FrameLog, REAL_SECS, SYNTHETIC_PER_KIND};
use crate::input::control::map_inputs;
use crate::input::message::TransportId;
use crate::input::queue::{Clock, InputQueue, Stamped};
use crate::input::transport::{IpcTransport, Transport, WebSocketTransport};
use crate::input::{InputState, add_connect_src, commands, wake_main};
use crate::input_plugin::InputPluginBuilder;
use crate::layout::{
    DockedRects, DockedSizes, LAYOUT_ENV, LayoutChoice, LayoutMode, LayoutSetting, PlatformFacts,
    ResolvedSetting, SelfTestOutcome, decide_auto, docked_rects, forced_choice, resolve_setting,
};
use crate::native_input::{MapController, MapInput, frame_in_rect};
use crate::orbit::orbit_camera;
use crate::overlay_check::{FrameCounter, OverlayFacts, skip_name};
use crate::pagewatch::PageWatch;
use crate::selftest::{self, CAPTURE_DELAYS_MS, CaptureError, CapturePolicy, MAP_COLOUR, classify};
use crate::surface_thread::{Done, Job, OnAcquired, Pipeline, SurfaceThread};
use crate::webui::{PageConfig, Region};

mod first_launch;
mod pointer;
mod repo_glue;

/// Label of the one window in `tauri.conf.json`.
const MAIN_WINDOW: &str = "main";
/// How often the timer thread wakes the event loop. With vsync the frame
/// rate is paced by presenting, so this only needs to be at least the
/// display rate of a common monitor.
const WAKE_INTERVAL: Duration = Duration::from_millis(8);
/// Frames keep coming this long after the last forwarded input, so a move
/// is drawn and presented even when the camera is otherwise still. Waking
/// once per input event was not enough: on Linux (tao on GTK) a drag
/// produced almost no frames. The measured span ends at the enqueue, so
/// this timer is not part of it.
const INPUT_FRAMES_FOR_MS: f64 = 500.0;
/// Seed of the synthetic city.
const CITY_SEED: u64 = 1;
/// Buildings in the shell's city without `--buildings`: enough to look like
/// a city, small enough to build in a moment at start-up.
pub const DEMO_BUILDINGS: u32 = 20_000;
/// Order in which `--bench input` measures the transports.
const BENCH_ORDER: [TransportId; 3] = [
    TransportId::Invoke,
    TransportId::PostMessage,
    TransportId::WebSocket,
];
/// How often `--overlay-check` prints frame counts.
const REPORT_INTERVAL: Duration = Duration::from_secs(5);
/// The self-test gives up when it has no readable capture this long after
/// it started (page never loaded, window occluded or minimised so no frame
/// is presented, captures keep failing).
const SELF_TEST_DEADLINE: Duration = Duration::from_secs(5);
/// Solid frames presented before the first capture, so the map really
/// shows the test colour on screen.
const SOLID_FRAMES_BEFORE_CAPTURE: u32 = 2;
/// Longest wait for the surface thread at shutdown (#50).
const SURFACE_SHUTDOWN_LIMIT: Duration = Duration::from_millis(500);
/// Background of the docked webviews before their page paints: the theme's
/// opaque panel colour (SDD 4.4; `--panel-opaque` in `ui/src/styles/
/// tokens.css`), so no flash of another colour shows beside the map.
fn docked_background(theme: atlas_api::Theme) -> Color {
    match theme {
        atlas_api::Theme::Night => Color(0x0F, 0x17, 0x2B, 0xFF),
        atlas_api::Theme::Blueprint => Color(0xFF, 0xFF, 0xFF, 0xFF),
    }
}

/// The shell-frame bench waits this long after the page loaded before its
/// first frame.
const PAGE_SETTLE: Duration = Duration::from_millis(1000);
/// The shell-frame bench gives up when the page has not loaded by then.
const PAGE_DEADLINE: Duration = crate::pagewatch::PAGE_CONTACT_DEADLINE;

/// Set from a webview's page-load handler (any thread), read by the render
/// loop.
type LoadedAt = Arc<Mutex<Option<Instant>>>;

/// Records a finished page load (every load, so a reload is seen too) and
/// wakes the render loop so it can send the page its configuration.
fn page_loaded(flag: &LoadedAt, webview: &Webview<Wry>, payload: &PageLoadPayload<'_>) {
    if payload.event() == PageLoadEvent::Finished {
        *flag
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        let _ = webview.run_on_main_thread(|| {});
    }
}

fn loaded_at(flag: &LoadedAt) -> Option<Instant> {
    *flag
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Everything the render loop needs. Built and used on the main thread only.
struct MainThreadState {
    window: Window<Wry>,
    config: WindowConfig,
    options: Options,
    /// The map: renderer, scene buffers, selection and animations (#106).
    /// `None` when the renderer did not start; the webviews still work.
    map: Option<MapRenderer>,
    bounds: (glam::DVec2, glam::DVec2),
    camera: MapCamera,
    started: Instant,
    /// Set when the last frame skipped for a reason that drawing again will
    /// not fix until the window changes (lost surface, oversize target).
    stalled: bool,
    report: Option<Report>,
    facts: PlatformFacts,
    phase: Phase,
    layout: LayoutMode,
    /// The full-window webview (overlay layout and the self-test).
    overlay: Option<Webview<Wry>>,
    overlay_loaded: LoadedAt,
    /// The decided configuration for the full-window page, sent after each
    /// page load (a reload runs the start-up initialization script again).
    overlay_script: Option<String>,
    /// The page load the script was last sent to.
    overlay_sent_for: Option<Instant>,
    /// The docked webviews (#128): top bar, rail column, inspector column.
    top_bar: Option<Webview<Wry>>,
    rail: Option<Webview<Wry>>,
    inspector: Option<Webview<Wry>>,
    docked: DockedRects,
    /// The session's docked widths the rectangles were last laid out with.
    docked_sizes: atlas_api::DockedSizes,
    input: mpsc::Receiver<MapInput>,
    controller: MapController,
    /// The user moved the camera: the orbit stops for good.
    user_camera: bool,
    /// Tells the timer thread whether frames are needed without events.
    wake: Arc<AtomicBool>,
    first_frame: Option<Instant>,
    /// Forwarded input from the page (overlay layout, #12).
    forwarded: Arc<InputQueue>,
    drained: Vec<Stamped>,
    /// Frames drawn, for the bench report.
    frames: Arc<AtomicU64>,
    /// Where each render-loop pass spent the main thread (`--bench input`,
    /// #50).
    frame_log: Arc<FrameLog>,
    /// The pass being timed, when `frame_log` is active.
    span: Option<FrameSpan>,
    /// The swap-chain thread (#50, decision 0025): acquire and present on their own thread.
    surface: Option<SurfaceThread<SurfaceLink>>,
    pipeline: Pipeline,
    /// Something changed that needs a frame: input, resize, layout (#105).
    dirty: bool,
    /// The frame-rate cap (#105). The display rate until the settings
    /// (M6) or low-power mode (#116) set another.
    pacer: FramePacer,
    /// The clock time the frame being drawn took its animated values from.
    sampled_ms: f64,
    /// `--overlay-check`: the frame total last logged on going idle.
    idle_logged: Option<u64>,
    /// `--bench shell-frame` (#14): the capture driving the frames.
    shell_frame: Option<ShellFrame>,
    /// Session state and the interface's command queue (#124).
    session: crate::session::Session,
    /// The open repository (#125).
    repo: repo_glue::RepoView,
    /// 2D or 3D, as the session asks.
    mode: atlas_render::ModeSwitch,
    /// Select and hover with the pointer (#131).
    pointer: pointer::PointerGlue,
}

/// The shell-frame capture while it runs.
struct ShellFrame {
    driver: Driver,
    waker: BenchWaker,
    started: Instant,
    /// Marked by the page's first command: a load that finished is not
    /// enough, since a failed load shows an error page and finishes too (#46).
    watch: Arc<PageWatch>,
}

/// Asks the event loop for the next frame as soon as one is done, so the
/// capture renders continuously instead of at the timer's pace. At most one
/// request is outstanding.
struct BenchWaker {
    tx: mpsc::Sender<()>,
    pending: Arc<AtomicBool>,
}

impl BenchWaker {
    fn request(&self) {
        if !self.pending.swap(true, Ordering::Relaxed) {
            let _ = self.tx.send(());
        }
    }
}

/// The self-test while it runs.
struct SelfTestRun {
    started: Instant,
    attempt: usize,
    solid_frames: u32,
    capture_ms: f64,
    policy: CapturePolicy,
}

enum Phase {
    SelfTest(SelfTestRun),
    Decided,
}

struct Report {
    since: Instant,
    counter: FrameCounter,
}

/// Starts the shell. Returns when the window is closed.
pub fn run(mut options: Options) {
    let started = Instant::now();
    // A folder that cannot be opened is refused before any window (#125).
    if let Some(path) = &options.repo
        && let Err(e) = crate::repo::validate_root(path)
    {
        eprintln!("atlas-app: cannot open {}: {}", path.display(), e.message);
        std::process::exit(2);
    }
    // A bad report folder must cost nothing: check it before any work (#46).
    if options.bench.is_some() {
        let out = options.out.clone().unwrap_or_else(default_out);
        if let Err(e) = atlas_bench::ensure_writable_dir(&out) {
            eprintln!("atlas-app: {e:#}");
            std::process::exit(1);
        }
    }
    // The input bench measures overlay layout only (decision 0009).
    if options.bench.is_some() && options.layout.is_none() {
        options.layout = Some(LayoutSetting::Overlay);
    }
    // The shell-frame bench builds its city before any window exists.
    let prepared = BenchArgs::from_options(&options).map(|args| {
        bench::prepare(args).unwrap_or_else(|e| {
            eprintln!("atlas-app: {e}");
            std::process::exit(1);
        })
    });
    let resolved = resolve_setting(options.layout, std::env::var(LAYOUT_ENV).ok().as_deref());
    if let Some(warning) = &resolved.warning {
        eprintln!("atlas-app: {warning}");
    }
    let (theme, warning) = crate::theme::resolve_theme(
        options.theme,
        std::env::var(crate::theme::THEME_ENV).ok().as_deref(),
    );
    if let Some(warning) = warning {
        eprintln!("atlas-app: {warning}");
    }
    options.theme = Some(theme);
    // Built here, on the main thread, so the queue knows which thread that is.
    let queue = Arc::new(InputQueue::new(Clock::new()));
    let frames = Arc::new(AtomicU64::new(0));
    let frame_log = Arc::new(FrameLog::default());

    let wanted: Vec<TransportId> = if options.input_bench() {
        BENCH_ORDER.to_vec()
    } else {
        vec![options.transport]
    };
    let mut transports: Vec<Arc<dyn Transport>> = Vec::new();
    let mut ws_listener = None;
    for id in wanted {
        if id == TransportId::WebSocket {
            match WebSocketTransport::bind() {
                Ok((ws, listener)) => {
                    let ws = Arc::new(ws);
                    ws_listener = Some((ws.clone(), listener));
                    transports.push(ws);
                }
                Err(e) => {
                    eprintln!("atlas-app: could not open the WebSocket input transport: {e}");
                    std::process::exit(1);
                }
            }
        } else {
            transports.push(Arc::new(IpcTransport(id)));
        }
    }

    let mut context = crate::context();
    // Only a transport in use may widen the page's connect-src.
    for src in transports.iter().filter_map(|t| t.connect_src()) {
        let security = &mut context.config_mut().app.security;
        for csp in [&mut security.csp, &mut security.dev_csp] {
            if let Some(c) = csp.as_mut() {
                *c = Csp::Policy(add_connect_src(&c.to_string(), &src));
            }
        }
    }

    let bench = options.input_bench().then(|| {
        let label = options.host_label.clone().unwrap_or_default();
        let ctx = atlas_bench::Context::new(&label).unwrap_or_else(|e| {
            eprintln!("atlas-app: {e}");
            std::process::exit(2);
        });
        Bench::new(
            ctx,
            options.out.clone().unwrap_or_else(default_out),
            options.real_secs.unwrap_or(REAL_SECS),
            options.synthetic_per_kind.unwrap_or(SYNTHETIC_PER_KIND),
            options.buildings.unwrap_or(BENCH_BUILDINGS),
            options.layering.as_str(),
            frames.clone(),
        )
        .with_frame_log(frame_log.clone())
        .with_run_mode(
            options.input_present_mode.as_str(),
            options.diagnostic_slugs(),
        )
        .with_pacing(
            options
                .synthetic_rate
                .unwrap_or(crate::input::bench::SYNTHETIC_RATE_HZ),
            options.no_catch_up,
        )
    });
    let input_state = InputState::new(queue.clone(), transports, bench);
    let page_watch = input_state.watch();
    if options.input_bench() {
        queue.start_log();
        frame_log.start();
    }

    let (state_tx, state_rx) = mpsc::channel::<MainThreadState>();
    let (input_tx, input_rx) = mpsc::channel::<MapInput>();
    // The timer wake-up is for the interactive shell; shell-frame has its own.
    let wake = Arc::new(AtomicBool::new(prepared.is_none()));
    let setup_wake = wake.clone();
    let (bench_tx, bench_rx) = mpsc::channel::<()>();
    let bench_pending = Arc::new(AtomicBool::new(false));
    let bench_waker = BenchWaker {
        tx: bench_tx,
        pending: bench_pending.clone(),
    };
    let setup_options = options.clone();
    let forwarded = Forwarded {
        queue: queue.clone(),
        frames,
        frame_log,
        shell_frame: prepared.map(|p| (p, bench_waker)),
        watch: page_watch.clone(),
    };
    // The API event stream (#121). Its thread only ends with the process.
    let api_hub = crate::api::spawn_hub_with_theme(theme).unwrap_or_else(|e| {
        eprintln!("atlas-app: could not start the API event hub: {e}");
        std::process::exit(1);
    });
    let mut app = tauri::Builder::default()
        .manage(input_state)
        .manage(api_hub)
        // API commands (#121) go to the tauri-specta handler; the M0 input
        // commands keep their own handler, unchanged.
        .invoke_handler(crate::api::merge_handlers(
            crate::api::builder::<Wry>().invoke_handler(),
            tauri::generate_handler![
                commands::input_event,
                commands::input_clock,
                commands::input_config,
                commands::input_page_info,
                commands::input_bench_part,
                commands::input_window_ready,
                commands::input_bench_abort,
                commands::input_bench_begin,
                commands::input_measurement_clean,
                commands::input_bench_focus,
            ],
        ))
        .setup(move |app| {
            let state = setup(
                app.handle(),
                &setup_options,
                &resolved,
                started,
                input_rx,
                setup_wake,
                forwarded,
            )?;
            // The receiver lives in the run-loop callback below, which is
            // alive for the whole run, so this send cannot fail.
            let _ = state_tx.send(state);
            Ok(())
        })
        .build(context)
        .unwrap_or_else(|e| {
            eprintln!("atlas-app: could not start Tauri: {e}");
            std::process::exit(1);
        });
    // Native pointer, wheel and key events for the docked map.
    app.wry_plugin(InputPluginBuilder::new(input_tx));

    if let Some((ws, listener)) = ws_listener {
        let handle = app.handle().clone();
        let q = queue.clone();
        if let Err(e) = ws.serve(listener, queue.clone(), move || wake_main(&handle, &q)) {
            eprintln!("atlas-app: the WebSocket input transport did not start: {e}");
        }
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_waker(app.handle().clone(), running.clone(), wake, queue);
    spawn_bench_waker(app.handle().clone(), bench_rx, bench_pending);
    if options.input_bench() {
        // No report: nothing was measured, and an empty one would read as a result.
        let handle = app.handle().clone();
        let message = crate::pagewatch::no_contact_message("input bench");
        if let Err(e) = page_watch.spawn(crate::pagewatch::PAGE_CONTACT_DEADLINE, move || {
            eprintln!("atlas-app: {message}");
            handle.exit(1);
        }) {
            eprintln!("atlas-app: no page watch thread: {e}");
        }
    }

    let input_bench = options.input_bench();
    let mut state: Option<MainThreadState> = None;
    app.run(move |handle, event| {
        if state.is_none()
            && let Ok(s) = state_rx.try_recv()
        {
            state = Some(s);
        }
        match event {
            RunEvent::MainEventsCleared => {
                if let Some(s) = state.as_mut() {
                    s.frame();
                }
            }
            // A drag over the page: with child webviews the event comes
            // per webview, with the content layering per window (#137).
            RunEvent::WebviewEvent {
                event: tauri::WebviewEvent::DragDrop(drag),
                ..
            } => {
                if let Some(s) = state.as_mut() {
                    s.drag_drop(&drag);
                }
            }
            RunEvent::WindowEvent { label, event, .. } if label == MAIN_WINDOW => {
                // Unsaved edits in the code panel (#144): the window stays
                // open and the page asks; `frame` closes it once it confirms.
                if let WindowEvent::CloseRequested { api, .. } = &event
                    && let Some(s) = state.as_mut()
                    && !s.session.request_close()
                {
                    api.prevent_close();
                    return;
                }
                if let WindowEvent::DragDrop(drag) = &event
                    && let Some(s) = state.as_mut()
                {
                    s.drag_drop(drag);
                }
                if let Some(s) = state.as_mut() {
                    s.window_event(&event);
                }
                // Drop the renderer, and with it the surface, while the
                // native window still exists.
                if matches!(
                    event,
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                ) {
                    if let Some(s) = state.as_mut() {
                        s.stop_surface_thread();
                        s.stop_repo();
                    }
                    state = None;
                }
            }
            // The window was closed (no exit code): the input bench writes its
            // report only after the last transport, so this run measured
            // nothing. Say so and fail (#46).
            RunEvent::ExitRequested {
                code: None, api, ..
            } if input_bench => {
                eprintln!(
                    "atlas-app: the window was closed during the input bench; no report was written"
                );
                api.prevent_exit();
                handle.exit(1);
            }
            // Quitting (Cmd+Q on macOS) with unsaved edits asks first, as
            // closing the window does (#144).
            RunEvent::ExitRequested {
                code: None, api, ..
            } if state.as_mut().is_some_and(|s| !s.session.request_close()) => {
                api.prevent_exit();
            }
            RunEvent::Exit => running.store(false, Ordering::Relaxed),
            _ => {}
        }
    });
}

/// Wakes the event loop at a steady rate while `wake` is set, or for
/// [`INPUT_FRAMES_FOR_MS`] after the last forwarded input, so
/// `MainEventsCleared` keeps coming while the camera moves or the self-test
/// waits. Runs nothing on its own thread but the wake-up.
fn spawn_waker(
    handle: tauri::AppHandle<Wry>,
    running: Arc<AtomicBool>,
    wake: Arc<AtomicBool>,
    input: Arc<InputQueue>,
) {
    let spawned = thread::Builder::new()
        .name("atlas-wake".into())
        .spawn(move || {
            while running.load(Ordering::Relaxed) {
                thread::sleep(WAKE_INTERVAL);
                let busy = wake.load(Ordering::Relaxed)
                    || input.since_last_push_ms() < INPUT_FRAMES_FOR_MS;
                if busy && handle.run_on_main_thread(|| {}).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("atlas-app: no wake-up thread, the scene will only move on events: {e}");
    }
}

/// Posts a wake-up to the event loop for each request from the shell-frame
/// capture, so the next frame follows the last as fast as the loop allows.
/// Ends when the capture (the only sender) is dropped. Runs nothing but the
/// wake-up.
fn spawn_bench_waker(
    handle: tauri::AppHandle<Wry>,
    requests: mpsc::Receiver<()>,
    pending: Arc<AtomicBool>,
) {
    let spawned = thread::Builder::new()
        .name("atlas-bench-wake".into())
        .spawn(move || {
            while requests.recv().is_ok() {
                pending.store(false, Ordering::Relaxed);
                if handle.run_on_main_thread(|| {}).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("atlas-app: no bench wake-up thread: {e}");
    }
}

/// The forwarded-input queue and frame counter, and the shell-frame capture
/// when one was asked for, handed to `setup`.
struct Forwarded {
    queue: Arc<InputQueue>,
    frames: Arc<AtomicU64>,
    frame_log: Arc<FrameLog>,
    shell_frame: Option<(Prepared, BenchWaker)>,
    watch: Arc<PageWatch>,
}

/// `docs/reports/m0` under the repository containing the current folder,
/// else the current folder (as `atlas-bench` does).
fn default_out() -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    workspace_reports(&cwd).unwrap_or(cwd)
}

fn workspace_reports(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(|dir| {
        let manifest = dir.join("Cargo.toml");
        let is_root = dir.join("crates").is_dir()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("[workspace]"));
        is_root.then(|| dir.join("docs/reports/m0"))
    })
}

fn main_window_config(handle: &tauri::AppHandle<Wry>) -> tauri::Result<WindowConfig> {
    handle
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW)
        .cloned()
        // tests/config.rs checks that the entry exists.
        .ok_or(tauri::Error::WindowNotFound)
}

/// What setup decided before any webview exists.
enum Plan {
    /// Decided already (forced, or nothing to measure).
    Decided(LayoutChoice),
    /// Run the self-test with the overlay page.
    SelfTest(CapturePolicy),
}

/// Creates the window, renderer and webviews in the order `layering` asks
/// for. A renderer failure is reported and the window stays up with the
/// webviews only, so the panels can still be checked.
fn setup(
    handle: &tauri::AppHandle<Wry>,
    options: &Options,
    resolved: &ResolvedSetting,
    started: Instant,
    input: mpsc::Receiver<MapInput>,
    wake: Arc<AtomicBool>,
    mut forwarded: Forwarded,
) -> Result<MainThreadState, Box<dyn std::error::Error>> {
    handle.manage(crate::editor::Settings {
        file: handle
            .path()
            .app_config_dir()
            .ok()
            .map(|p| p.join("settings.toml")),
        override_id: options.editor.clone(),
        ..Default::default()
    });
    let shell_frame = forwarded.shell_frame.take();
    let watch = forwarded.watch.clone();
    let config = main_window_config(handle)?;
    // The M0 sample panels stay for the runs that measure them (#127).
    let sample_panels = options.overlay_check || shell_frame.is_some();
    // The shell-frame bench presents without vsync and asks for its size;
    // `--input-present-mode no-vsync` is the input bench's diagnostic (#50).
    let pace = if shell_frame.is_some()
        || (options.input_bench() && options.input_present_mode == InputPresentMode::NoVsync)
    {
        PresentModePref::NoVsync
    } else {
        PresentModePref::Vsync
    };
    let policy = CapturePolicy {
        allow_prompt: options.self_test_capture,
    };
    let mut facts = PlatformFacts {
        os: std::env::consts::OS,
        window_transparent: config.transparent,
        // Updated once the renderer has started; assumed for the plan so the
        // content layering mode can create its page first.
        renderer_ok: true,
        page_forced_opaque: options.debug_opaque_page,
    };
    let plan = |facts: &PlatformFacts| match forced_choice(resolved) {
        Some(choice) => Plan::Decided(choice),
        None if !facts.renderer_ok => Plan::Decided(decide_auto(
            &SelfTestOutcome::Unavailable("nothing to measure without a map".to_owned()),
            facts,
        )),
        None => match selftest::precheck(policy) {
            Ok(()) => Plan::SelfTest(policy),
            Err(why) => Plan::Decided(decide_auto(&SelfTestOutcome::Unavailable(why), facts)),
        },
    };
    let overlay_loaded: LoadedAt = Arc::new(Mutex::new(None));
    let page_for = |plan: &Plan| match plan {
        Plan::SelfTest(_) => PageConfig::self_test(options.debug_opaque_page)
            .with_theme(options.theme.unwrap_or_default()),
        Plan::Decided(choice) => {
            PageConfig::decided(choice, Region::Full, options.debug_opaque_page)
                .with_theme(options.theme.unwrap_or_default())
                .with_sample_panels(sample_panels)
        }
    };

    // A page can report motion as soon as it loads, even before the
    // renderer is ready in content layering.
    let session = crate::session::Session::install(handle, options.theme.unwrap_or_default())?;
    let (window, renderer, overlay, plan) = match options.layering {
        Layering::Child => {
            let window = WindowBuilder::from_config(handle, &config)?.build()?;
            if shell_frame.is_some() {
                ask_bench_size(&window);
            }
            // The map's surface first, so its layer or swap chain exists
            // before any webview is added above it.
            let renderer = start_renderer(&window, pace, options.no_map, options.quality);
            facts.renderer_ok = renderer.is_ok();
            let plan = plan(&facts);
            let overlay = match &plan {
                Plan::Decided(c) if c.mode == LayoutMode::Docked => None,
                _ => {
                    let size = window.inner_size()?;
                    let loaded = overlay_loaded.clone();
                    let builder = WebviewBuilder::from_config(&config)
                        .auto_resize()
                        .initialization_script(page_for(&plan).init_script())
                        .on_page_load(move |webview, payload| {
                            page_loaded(&loaded, &webview, &payload);
                        });
                    let webview =
                        window.add_child(builder, tauri::PhysicalPosition::new(0, 0), size)?;
                    // Keys reach the input surface only while the webview
                    // has focus.
                    if let Err(e) = webview.set_focus() {
                        eprintln!("atlas-app: could not focus the webview: {e}");
                    }
                    Some(webview)
                }
            };
            (window, renderer, overlay, plan)
        }
        Layering::Content => {
            // The page exists before the renderer here, so it is planned
            // assuming the renderer starts; a failure is sent to the page
            // once it has loaded.
            let initial = plan(&facts);
            let loaded = overlay_loaded.clone();
            let webview_window = WebviewWindowBuilder::from_config(handle, &config)?
                .initialization_script(page_for(&initial).init_script())
                .on_page_load(move |webview_window, payload| {
                    page_loaded(&loaded, webview_window.as_ref(), &payload);
                })
                .build()?;
            if let Err(e) = webview_window.set_focus() {
                eprintln!("atlas-app: could not focus the webview: {e}");
            }
            let window = webview_window.as_ref().window();
            let overlay: Webview<Wry> = webview_window.as_ref().clone();
            if shell_frame.is_some() {
                ask_bench_size(&window);
            }
            let renderer = start_renderer(&window, pace, options.no_map, options.quality);
            facts.renderer_ok = renderer.is_ok();
            let plan = if facts.renderer_ok {
                initial
            } else {
                plan(&facts)
            };
            (window, renderer, Some(overlay), plan)
        }
    };

    if options.overlay_check {
        eprintln!(
            "{}",
            overlay_facts(
                &window,
                &config,
                options,
                renderer.as_ref().map_err(|e| &**e)
            )
            .line()
        );
    }

    let renderer = match renderer {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("atlas-app: the renderer did not start, showing the webview only: {e}");
            None
        }
    };

    let size = window.inner_size()?;
    let mut map = renderer.map(MapRenderer::new);
    let empty_start = first_launch::is_empty_start(options);
    let buildings = options
        .buildings
        .or(options.input_bench().then_some(BENCH_BUILDINGS))
        .unwrap_or(DEMO_BUILDINGS);
    let bounds = match map.as_mut() {
        // The shell-frame capture loads its own city into the map.
        Some(_) if let Some((prepared, _)) = &shell_frame => city_bounds(prepared.extent()),
        // A folder to open: its city comes from the index pipeline (#125).
        Some(_) if options.repo.is_some() => city_bounds((1, 1)),
        // First launch (#137): no folder and nothing to measure, so the
        // map shows the ground only and the page shows the drop target.
        Some(_) if empty_start => city_bounds((1, 1)),
        // The synthetic city through the scene worker, built here before
        // the first frame as before #106. Real repositories come through
        // the index pipeline's wiring, not here.
        Some(m) => {
            let clock = Instant::now();
            let built = synthetic_scene(buildings, CITY_SEED);
            for b in &built.batches {
                if let Err(e) = m.apply(b, 0.0) {
                    // Half a scene would draw spans its arrays do not hold:
                    // show the ground only and say why.
                    eprintln!(
                        "atlas-app: scene batch {} refused, showing no city: {e}",
                        b.version
                    );
                    m.clear();
                    break;
                }
            }
            eprintln!(
                "atlas-app: synthetic city of {buildings} buildings ready in {:.1} s",
                clock.elapsed().as_secs_f64()
            );
            city_bounds(built.extent)
        }
        None => demo_bounds(),
    };
    let camera = orbit_camera(0.0, bounds.0, bounds.1, size.width, size.height);
    let scale = window.scale_factor().unwrap_or(1.0);
    let shell_frame = match (shell_frame, map.as_mut()) {
        (Some((prepared, waker)), Some(m)) => {
            let facts = SurfaceFacts {
                scale_factor: window.scale_factor().ok(),
                layering: options.layering.as_str(),
                notes: Vec::new(),
            };
            let webview = bench::webview_facts(tauri::webview_version().ok());
            let mut prepared = prepared;
            if let Err(why) = prepared.load_into(m) {
                // The scene did not load: nothing honest to measure.
                let run = bench::unmeasured(&prepared, options.layering.as_str(), &why);
                let code = bench::write_report(prepared.context(), &run, prepared.out());
                std::process::exit(code);
            }
            Some(ShellFrame {
                driver: Driver::new(prepared, m.renderer(), facts, webview),
                waker,
                started: Instant::now(),
                watch,
            })
        }
        (Some((prepared, _)), None) => {
            // No renderer, nothing to measure: say so in the report.
            let run = bench::unmeasured(
                &prepared,
                options.layering.as_str(),
                "the renderer did not start",
            );
            let code = bench::write_report(prepared.context(), &run, prepared.out());
            std::process::exit(code);
        }
        (None, _) => None,
    };

    let mut state = MainThreadState {
        window,
        config,
        options: first_launch::stored_options(options),
        map,
        bounds,
        camera,
        started,
        stalled: false,
        report: options.overlay_check.then(|| Report {
            since: Instant::now(),
            counter: FrameCounter::default(),
        }),
        facts,
        phase: Phase::Decided,
        layout: LayoutMode::Overlay,
        overlay,
        overlay_loaded,
        overlay_script: None,
        overlay_sent_for: None,
        top_bar: None,
        rail: None,
        inspector: None,
        docked: docked_rects(size.width, size.height, scale, DockedSizes::default()),
        docked_sizes: atlas_api::DockedSizes::default(),
        input,
        controller: MapController::default(),
        user_camera: false,
        wake,
        first_frame: None,
        forwarded: forwarded.queue,
        drained: Vec::new(),
        frames: forwarded.frames,
        frame_log: forwarded.frame_log,
        span: None,
        surface: None,
        pipeline: Pipeline::default(),
        dirty: true,
        pacer: FramePacer::default(),
        sampled_ms: 0.0,
        idle_logged: None,
        shell_frame,
        session,
        repo: repo_glue::RepoView::new(first_launch::install_recent(handle)),
        mode: atlas_render::ModeSwitch::new(),
        pointer: pointer::PointerGlue::default(),
    };
    if let Some(path) = &options.repo {
        // Checked in `run` already; checked again in case it went since.
        match crate::repo::validate_root(path) {
            Ok(root) => state.open_repo(root, path.to_string_lossy().into_owned()),
            Err(e) => eprintln!("atlas-app: cannot open the folder: {}", e.message),
        }
    }
    // The swap-chain thread is the default (decision 0025). It starts here but
    // stays idle while the self-test runs: the self-test draws its solid
    // frames with the renderer's own acquire and present on the main thread
    // and never sends the thread a job, so a resize then finds the pipeline
    // idle and applies at once. The shell-frame bench drives its own frames
    // without vsync and keeps them on the main thread to measure them.
    let surface_state = if !options.uses_surface_thread() {
        "off: --no-surface-thread".to_owned()
    } else if state.map.is_none() {
        "off: no renderer".to_owned()
    } else if state.shell_frame.is_some() {
        "off: shell-frame bench".to_owned()
    } else {
        let wake = handle.clone();
        match SurfaceThread::spawn(move || {
            let _ = wake.run_on_main_thread(|| {});
        }) {
            Ok(t) => {
                eprintln!("atlas-app: surface thread on (acquire and present off the main thread)");
                state.surface = Some(t);
                "on".to_owned()
            }
            Err(e) => {
                eprintln!("atlas-app: no surface thread, drawing on the main thread: {e}");
                format!("off: could not start ({e})")
            }
        }
    };
    state.frame_log.set_surface_thread(surface_state);
    state.frame_log.set_present_mode(
        state
            .renderer()
            .and_then(Renderer::present_mode)
            .map(|m| format!("{m:?}")),
    );
    match plan {
        Plan::SelfTest(policy) => {
            eprintln!(
                "atlas self-test: started (method: {})",
                selftest::capture_method()
            );
            state.phase = Phase::SelfTest(SelfTestRun {
                started: Instant::now(),
                attempt: 0,
                solid_frames: 0,
                capture_ms: 0.0,
                policy,
            });
        }
        Plan::Decided(choice) => state.apply_choice(&choice),
    }
    state.update_wake();
    if let Some(b) = &state.shell_frame {
        b.waker.request();
    }
    Ok(state)
}

/// Ground bounds of a synthetic city of `extent` cells in world cells (x
/// east, y north is minus the row, as the scene data has them).
fn city_bounds(extent: (u32, u32)) -> (glam::DVec2, glam::DVec2) {
    let (w, h) = (f64::from(extent.0), f64::from(extent.1));
    (glam::DVec2::new(0.0, -h), glam::DVec2::new(w, 0.0))
}

/// Bounds of the default city, for the camera when no city is loaded here
/// (no renderer, or the shell-frame capture loads its own).
fn demo_bounds() -> (glam::DVec2, glam::DVec2) {
    let (source, _) = synthetic_source(DEMO_BUILDINGS, CITY_SEED);
    city_bounds(source.city.extent)
}

/// Asks for an inner size of the bench size in physical pixels (decision
/// 0002). Some systems resize later, so the size really obtained is read from
/// the renderer's surface as the capture runs; see [`Driver::wants_borderless`].
fn ask_bench_size(window: &Window<Wry>) {
    let (w, h) = bench::REQUESTED_SIZE;
    if let Err(e) = window.set_size(tauri::PhysicalSize::new(w, h)) {
        eprintln!("atlas-app: could not size the window: {e}");
    }
}

fn start_renderer(
    window: &Window<Wry>,
    present_mode: PresentModePref,
    no_map: bool,
    quality: Option<RenderQuality>,
) -> Result<Renderer, Box<dyn std::error::Error>> {
    if no_map {
        return Err("not started (--no-map)".into());
    }
    // Physical pixels, never logical (decision 0002).
    let size = window.inner_size()?;
    let renderer = Renderer::new_blocking(
        RenderTarget::Window(Arc::new(window.clone())),
        PhysicalSize::new(size.width, size.height),
        RendererOptions {
            present_mode,
            quality: quality.unwrap_or_default(),
            ..RendererOptions::default()
        },
    )?;
    Ok(renderer)
}

fn overlay_facts(
    window: &Window<Wry>,
    config: &WindowConfig,
    options: &Options,
    renderer: Result<&Renderer, &dyn std::error::Error>,
) -> OverlayFacts {
    let size = window
        .inner_size()
        .map(|s| (s.width, s.height))
        .unwrap_or((0, 0));
    let background = if config.transparent {
        "transparent".to_owned()
    } else {
        config
            .background_color
            .map_or_else(|| "default".to_owned(), |c| format!("{c:?}"))
    };
    let none = || "none".to_owned();
    let mut facts = OverlayFacts {
        os: std::env::consts::OS,
        layering: options.layering.as_str(),
        window_transparent_config: config.transparent,
        decorated: window.is_decorated().ok(),
        webview_background_config: background,
        adapter: none(),
        backend: none(),
        device_type: none(),
        surface_format: none(),
        view_format: none(),
        alpha_mode: none(),
        present_mode: none(),
        surface_size: size,
        scale_factor: window.scale_factor().ok(),
        renderer_error: None,
    };
    match renderer {
        Ok(r) => {
            let info = r.adapter_info();
            facts.adapter = info.name.clone();
            facts.backend = format!("{:?}", info.backend);
            facts.device_type = format!("{:?}", info.device_type);
            facts.surface_format = r.surface_format().map_or_else(none, |f| format!("{f:?}"));
            facts.view_format = format!("{:?}", r.color_format());
            facts.alpha_mode = r.alpha_mode().map_or_else(none, |a| format!("{a:?}"));
            facts.present_mode = r.present_mode().map_or_else(none, |p| format!("{p:?}"));
            let s = r.size();
            facts.surface_size = (s.width, s.height);
        }
        Err(e) => facts.renderer_error = Some(e.to_string()),
    }
    facts
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

impl MainThreadState {
    /// The start-up theme (`--theme`, #126); `run` always sets it.
    fn theme(&self) -> atlas_api::Theme {
        self.options.theme.unwrap_or_default()
    }

    /// Applies a decided layout: logs it, tells the page, and in docked
    /// layout swaps the full-window webview for the three docked ones.
    fn apply_choice(&mut self, choice: &LayoutChoice) {
        self.dirty = true;
        eprintln!("{}", choice.line());
        crate::layout_report::save(choice);
        self.phase = Phase::Decided;
        self.layout = choice.mode;
        self.session
            .set_docked_layout(choice.mode == LayoutMode::Docked);
        let opaque = self.options.debug_opaque_page;
        let sample = self.options.overlay_check || self.shell_frame.is_some();
        match choice.mode {
            LayoutMode::Overlay => {
                if self.overlay.is_some() {
                    let script = PageConfig::decided(choice, Region::Full, opaque)
                        .with_theme(self.theme())
                        .with_sample_panels(sample)
                        .update_script();
                    self.overlay_script = Some(script);
                    self.overlay_sent_for = None;
                    self.flush_overlay_update();
                }
            }
            LayoutMode::Docked => {
                if let Some(overlay) = &self.overlay
                    && let Err(e) = overlay.hide()
                {
                    eprintln!("atlas-app: could not hide the full-window webview: {e}");
                }
                self.overlay_script = None;
                self.refresh_docked_rects();
                // Child webviews are added here, on the main thread from
                // set-up or the run loop, never from a command: `add_child`
                // deadlocks from a synchronous command on Windows (wry 583).
                for region in [Region::TopBar, Region::Rail, Region::Inspector] {
                    let page = PageConfig::decided(choice, region, opaque).with_theme(self.theme());
                    match self.add_docked(region, &page) {
                        Ok(webview) => match region {
                            Region::TopBar => self.top_bar = Some(webview),
                            Region::Rail => self.rail = Some(webview),
                            _ => self.inspector = Some(webview),
                        },
                        Err(e) => eprintln!(
                            "atlas-app: could not add the docked {} webview: {e}",
                            region.as_str()
                        ),
                    }
                }
                self.reframe();
            }
        }
        self.update_wake();
    }

    /// Sends the decided configuration to the full-window page after each
    /// load. A script run before the page loads would be lost with the blank
    /// document, and a reload would otherwise bring back the start-up page.
    fn flush_overlay_update(&mut self) {
        let Some(loaded) = loaded_at(&self.overlay_loaded) else {
            return;
        };
        if self.overlay_sent_for == Some(loaded) {
            return;
        }
        if let (Some(webview), Some(script)) = (&self.overlay, &self.overlay_script) {
            if let Err(e) = webview.eval(script.clone()) {
                eprintln!("atlas-app: could not update the page: {e}");
            }
            self.overlay_sent_for = Some(loaded);
            self.update_wake();
            // The input bench needs the window in front for each transport's
            // run (#50): a window behind another is occluded, its frames are
            // skipped and its page is throttled. On macOS this activates the
            // app (tao: makeKeyAndOrderFront + activateIgnoringOtherApps).
            if self.options.input_bench()
                && let Err(e) = self.window.set_focus()
            {
                eprintln!("atlas-app: could not bring the window to the front: {e}");
            }
        }
    }

    fn add_docked(&self, region: Region, page: &PageConfig) -> tauri::Result<Webview<Wry>> {
        let rect = self.region_rect(region);
        let builder = WebviewBuilder::new(region.label(), self.config.url.clone())
            .initialization_script(page.init_script())
            .background_color(docked_background(self.theme()));
        self.window.add_child(
            builder,
            tauri::PhysicalPosition::new(rect.x, rect.y),
            tauri::PhysicalSize::new(rect.width.max(1), rect.height.max(1)),
        )
    }

    fn region_rect(&self, region: Region) -> crate::layout::PxRect {
        match region {
            Region::TopBar => self.docked.top,
            Region::Rail => self.docked.rail,
            Region::Inspector => self.docked.inspector,
            Region::Full => crate::layout::PxRect {
                x: 0,
                y: 0,
                width: self.docked.top.width,
                height: self.docked.top.height + self.docked.map.height,
            },
        }
    }

    /// Moves the docked webviews to their rectangles. Called on each resize
    /// event and each change of the docked widths, never animated.
    fn place_docked_webviews(&self) {
        for (region, webview) in [
            (Region::TopBar, &self.top_bar),
            (Region::Rail, &self.rail),
            (Region::Inspector, &self.inspector),
        ] {
            let rect = self.region_rect(region);
            if let Some(w) = webview
                && let Err(e) = w.set_bounds(tauri::Rect {
                    position: tauri::PhysicalPosition::new(rect.x, rect.y).into(),
                    size: tauri::PhysicalSize::new(rect.width.max(1), rect.height.max(1)).into(),
                })
            {
                eprintln!(
                    "atlas-app: could not place the {} webview: {e}",
                    region.as_str()
                );
            }
        }
    }

    /// The interface changed the docked widths (#128): lay the rectangles
    /// out again, move the webviews and, until the user moved the camera,
    /// frame the city in the new map rectangle. True when anything moved.
    fn docked_sizes_frame(&mut self) -> bool {
        if self.layout != LayoutMode::Docked
            || self.session.state().snapshot().docked == self.docked_sizes
        {
            return false;
        }
        self.refresh_docked_rects();
        self.place_docked_webviews();
        if !self.user_camera {
            self.reframe();
        }
        true
    }

    /// The map's size in physical pixels: the renderer's, or the size it is
    /// about to take when a resize waits for the swap-chain thread (#50), so
    /// layout and input use the window's real size meanwhile.
    fn surface_size(&self) -> (u32, u32) {
        if let Some(size) = self.pipeline.pending_resize() {
            size
        } else if let Some(r) = self.renderer() {
            let s = r.size();
            (s.width, s.height)
        } else {
            self.window
                .inner_size()
                .map(|s| (s.width, s.height))
                .unwrap_or((0, 0))
        }
    }

    fn refresh_docked_rects(&mut self) {
        let (w, h) = self.surface_size();
        let scale = self.window.scale_factor().unwrap_or(1.0);
        self.docked_sizes = self.session.state().snapshot().docked;
        self.docked = docked_rects(w, h, scale, self.docked_sizes.into());
    }

    /// Frames the city for the current layout (the orbit's start, or the
    /// user's "fit everything").
    fn reframe(&mut self) {
        let (w, h) = self.surface_size();
        let (min, max) = self.bounds;
        let map = self.map_rect((w, h));
        // A laid-out city: navigation's fit, at the project's opening level
        // (SDD 4.2: under 30 files opens at Files, one file at Symbols;
        // #129).
        if self.session.nav().world().is_some() {
            self.camera.set_viewport(w, h);
            let view = self.nav_view_for((w, h));
            let ctx = crate::nav::NavCtx {
                camera: &mut self.camera,
                view,
                now_ms: self.forwarded.clock().now_ms(),
                map_level: self.map.as_ref().and_then(MapRenderer::zoom_level),
                bounds: (min, max),
            };
            let pose = self.session.nav().fit_pose(&ctx);
            pose.apply(ctx.camera);
            return;
        }
        if self.layout == LayoutMode::Docked {
            frame_in_rect(&mut self.camera, min, max, (w, h), self.docked.map);
        } else if !map.is_empty() {
            frame_in_rect(&mut self.camera, min, max, (w, h), map);
        } else {
            self.camera.set_viewport(w, h);
            self.camera.fit(min, max);
        }
    }

    /// The visible map area navigation frames and locates in (#129): the
    /// docked map's rectangle, else what the panels leave (empty: the whole
    /// surface).
    fn nav_view_for(&self, surface: (u32, u32)) -> crate::layout::PxRect {
        if self.layout == LayoutMode::Docked {
            self.docked.map
        } else {
            self.map_rect(surface)
        }
    }

    /// Runs `f` with navigation's view of this frame: the camera, the
    /// visible map area, the clock and the renderer's zoom level.
    fn with_nav<T>(
        &mut self,
        f: impl FnOnce(&mut crate::session::Session, &mut crate::nav::NavCtx<'_>) -> T,
    ) -> T {
        let view = self.nav_view_for(self.surface_size());
        let mut ctx = crate::nav::NavCtx {
            camera: &mut self.camera,
            view,
            now_ms: self.forwarded.clock().now_ms(),
            map_level: self.map.as_ref().and_then(MapRenderer::zoom_level),
            bounds: self.bounds,
        };
        f(&mut self.session, &mut ctx)
    }

    /// The part of the surface the panels leave to the map in overlay layout
    /// (#127); empty when nothing is inset.
    fn map_rect(&self, surface: (u32, u32)) -> crate::layout::PxRect {
        let scale = self.window.scale_factor().unwrap_or(1.0);
        crate::insets::map_rect(self.session.state().snapshot().insets, scale, surface)
    }

    fn update_wake(&self) {
        let orbit = (!self.options.no_orbit && !self.user_camera && !self.repo_open())
            || self.options.input_bench();
        let unsent = self.overlay_script.is_some()
            && (self.overlay_sent_for.is_none()
                || self.overlay_sent_for != loaded_at(&self.overlay_loaded));
        let waiting = matches!(self.phase, Phase::SelfTest(_))
            || unsent
            || self.session.wants_frame()
            || self.pointer.pending()
            || self.repo_backlog();
        let now = self.now_ms();
        // A change the frame-rate cap held back needs the timer to come
        // back for it (never with the display rate: always ready).
        let held = self.dirty && !self.pacer.ready(now);
        let animating = self.animating(now) || held;
        // The shell-frame capture asks for its own frames; the timer would
        // add irregular ones.
        self.wake.store(
            (orbit || waiting || animating) && self.shell_frame.is_none(),
            Ordering::Relaxed,
        );
    }

    /// [`InputQueue`]'s clock, the one events are stamped with, ms.
    fn now_ms(&self) -> f64 {
        self.forwarded.clock().now_ms()
    }

    fn frame(&mut self) {
        if self.frame_log.active() {
            self.span = Some(FrameSpan {
                start: self.now_ms(),
                ..FrameSpan::default()
            });
        }
        self.frame_inner();
        if let Some(mut span) = self.span.take() {
            span.end = self.now_ms();
            self.frame_log.record(span);
        }
        // The page confirmed a held-back close (#144): close for real; the
        // close request this sends now passes.
        if self.session.take_close()
            && let Err(e) = self.window.close()
        {
            eprintln!("atlas-app: could not close the window: {e}");
        }
    }

    fn frame_inner(&mut self) {
        self.flush_overlay_update();
        // Click thresholds are in logical pixels (#131).
        let scale = self.window.scale_factor().unwrap_or(1.0);
        self.controller.set_scale(scale);
        if let Some(map) = self.map.as_mut() {
            map.set_label_display_scale(scale as f32);
        }
        self.handle_input();
        self.handle_forwarded();
        let before = self.camera;
        self.dirty |= self.pointer_frame();
        let insets = self.session.state().snapshot().insets;
        let (changed, commanded) = self.with_nav(|s, ctx| s.drain_for_frame(ctx, &before));
        // A cut already landed. Protect its pose before an inset change,
        // dock resize or newly ready repository can fit the city again.
        self.dirty |= changed;
        self.user_camera |= commanded;
        if self.session.state().snapshot().insets != insets && !self.user_camera {
            self.reframe();
        }
        self.dirty |= self.docked_sizes_frame();
        self.dirty |= self.repo_frame();
        // Advance any flight and publish the location, including after a cut.
        self.dirty |= self.with_nav(|s, ctx| s.nav_frame(ctx));
        // Commands may have changed the selection: light it in this frame.
        self.dirty |= self.sync_highlight();
        if self.shell_frame.is_some() {
            self.shell_frame_step();
            return;
        }
        if let Phase::SelfTest(_) = self.phase {
            self.self_test_frame();
        } else if self.surface.is_some() {
            // Also while stalled: finished jobs must still be taken (#50).
            self.draw_threaded();
        } else if !self.stalled && self.frame_wanted() {
            self.draw();
        }
        self.session.map_camera(&self.camera, self.now_ms());
        // An animation started or ended during this pass: the timer follows.
        self.update_wake();
        self.log_idle();
        // Report even while stalled, so a run that froze still says why.
        if let Some(report) = self.report.as_mut() {
            let secs = report.since.elapsed();
            if secs >= REPORT_INTERVAL {
                eprintln!("{}", report.counter.line(secs.as_secs_f64()));
                report.since = Instant::now();
                report.counter = FrameCounter::default();
            }
        }
    }

    /// One frame of the shell-frame capture, then a request for the next.
    fn shell_frame_step(&mut self) {
        let Some(map) = self.map.as_mut() else {
            return;
        };
        let Some(bench) = self.shell_frame.as_mut() else {
            return;
        };
        // The idle pass starts once the page has loaded and had a moment to
        // paint, so a load never falls inside a measured pass.
        // The page must also have run its script (first command to the shell),
        // or a dev build without `pnpm --dir ui dev` would measure an error page.
        let page_ready = bench.watch.contacted()
            && loaded_at(&self.overlay_loaded).is_some_and(|t| t.elapsed() >= PAGE_SETTLE);
        if !page_ready {
            if bench.started.elapsed() > PAGE_DEADLINE {
                let why = if bench.watch.contacted() {
                    format!(
                        "the web layer did not finish loading within {} s",
                        PAGE_DEADLINE.as_secs()
                    )
                } else {
                    crate::pagewatch::no_contact_message("shell-frame")
                };
                let action = bench.driver.abort(why);
                self.apply_bench(action);
            } else {
                bench.waker.request();
            }
            return;
        }
        if bench.driver.wants_borderless() {
            // The decorated window did not get the size: try one without
            // decorations (a Resized event then restarts the warm-up).
            match self.window.set_decorations(false) {
                Ok(()) => {
                    ask_bench_size(&self.window);
                    bench.driver.note_borderless();
                }
                Err(e) => eprintln!("atlas-app: could not remove the window decorations: {e}"),
            }
        }
        let action = bench.driver.frame(map, || {});
        self.apply_bench(action);
    }

    fn apply_bench(&mut self, action: Action) {
        match action {
            Action::Continue => {}
            Action::StartBusyPage => {
                if let Err(why) = self.start_bench_busy_page()
                    && let Some(b) = self.shell_frame.as_mut()
                {
                    // A busy pass without the animation would look like
                    // evidence; stop instead.
                    let action = b.driver.abort(why);
                    self.apply_bench(action);
                    return;
                }
            }
            Action::Finished(run) => {
                let Some(bench) = self.shell_frame.take() else {
                    return;
                };
                let code = bench::write_report(bench.driver.context(), &run, bench.driver.out());
                self.window.app_handle().exit(code);
                return;
            }
        }
        if let Some(b) = &self.shell_frame {
            b.waker.request();
        }
    }

    /// Tells the full-window page to animate one panel.
    fn start_bench_busy_page(&mut self) -> Result<(), String> {
        let Some(overlay) = &self.overlay else {
            return Err("there is no web layer to animate".to_owned());
        };
        let choice = LayoutChoice {
            mode: LayoutMode::Overlay,
            reason: crate::layout::LayoutReason::Forced("--bench shell-frame".into()),
        };
        let script = PageConfig::decided(&choice, Region::Full, false)
            .with_theme(self.theme())
            .with_bench_busy(true)
            .with_sample_panels(true)
            .update_script();
        overlay
            .eval(script)
            .map_err(|e| format!("could not start the panel animation: {e}"))
    }

    fn note_first_frame(&mut self) {
        if self.first_frame.is_none() {
            let now = Instant::now();
            self.first_frame = Some(now);
            if self.options.overlay_check {
                eprintln!(
                    "atlas overlay-check: first frame presented {:.0} ms after start",
                    ms(now - self.started)
                );
            }
        }
    }

    /// One frame of the self-test: the map in the test colour, then a
    /// capture once the page has painted.
    fn self_test_frame(&mut self) {
        let Some(renderer) = self.renderer_mut() else {
            self.finish_self_test(SelfTestOutcome::Unavailable(
                "the renderer did not start".to_owned(),
            ));
            return;
        };
        let stats = renderer.render_solid(MAP_COLOUR);
        if let Some(report) = self.report.as_mut() {
            report.counter.record(&stats);
        }
        let Phase::SelfTest(run) = &mut self.phase else {
            return;
        };
        if stats.skipped.is_none() {
            run.solid_frames += 1;
            self.note_first_frame();
        }
        if let Some(outcome) = self.step_self_test() {
            self.finish_self_test(outcome);
        }
    }

    /// Takes a capture when one is due. `Some` when the test is over.
    fn step_self_test(&mut self) -> Option<SelfTestOutcome> {
        let content = self.surface_size();
        let Phase::SelfTest(run) = &mut self.phase else {
            return None;
        };
        let loaded = loaded_at(&self.overlay_loaded);
        if run.started.elapsed() > SELF_TEST_DEADLINE {
            return Some(SelfTestOutcome::Inconclusive(format!(
                "no readable capture within {} s (page loaded: {}, test frames presented: {}, \
                 captures: {})",
                SELF_TEST_DEADLINE.as_secs(),
                if loaded.is_some() { "yes" } else { "no" },
                run.solid_frames,
                run.attempt
            )));
        }
        let loaded = loaded?;
        let due = loaded + Duration::from_millis(CAPTURE_DELAYS_MS[run.attempt]);
        if Instant::now() < due || run.solid_frames < SOLID_FRAMES_BEFORE_CAPTURE {
            return None;
        }
        let clock = Instant::now();
        let captured = selftest::capture_window(&self.window, run.policy);
        run.capture_ms += ms(clock.elapsed());
        run.attempt += 1;
        let last = run.attempt == CAPTURE_DELAYS_MS.len();
        match captured {
            Ok(capture) => {
                let reading = classify(&capture, content);
                if self.options.overlay_check {
                    eprintln!(
                        "atlas self-test: capture {} of {}x{}: {reading:?}",
                        run.attempt, capture.width, capture.height
                    );
                }
                (!reading.worth_retrying() || last).then(|| reading.outcome())
            }
            Err(CaptureError::Unavailable(why)) => Some(SelfTestOutcome::Unavailable(why)),
            Err(CaptureError::Failed(why)) => {
                if self.options.overlay_check {
                    eprintln!("atlas self-test: capture {} failed: {why}", run.attempt);
                }
                last.then(|| SelfTestOutcome::Inconclusive(format!("capture failed: {why}")))
            }
        }
    }

    fn finish_self_test(&mut self, outcome: SelfTestOutcome) {
        let (attempts, capture_ms) = match &self.phase {
            Phase::SelfTest(run) => (run.attempt, run.capture_ms),
            Phase::Decided => (0, 0.0),
        };
        let now = Instant::now();
        let after_load = loaded_at(&self.overlay_loaded)
            .map_or_else(|| "never".to_owned(), |t| format!("{:.0} ms", ms(now - t)));
        let first_frame = self.first_frame.map_or_else(
            || "none".to_owned(),
            |t| format!("{:.0} ms", ms(t - self.started)),
        );
        eprintln!(
            "atlas self-test: {outcome:?}; method={}; captures={attempts}; capture_ms_total={capture_ms:.1}; \
             first_frame_after_start={first_frame}; done_after_page_load={after_load}; \
             done_after_start={:.0} ms",
            selftest::capture_method(),
            ms(now - self.started),
        );
        let choice = decide_auto(&outcome, &self.facts);
        self.apply_choice(&choice);
    }

    /// Applies native input to the camera. Only docked layout has a map
    /// that no webview covers; in overlay layout the webview gets all input
    /// (#12 forwards it).
    fn handle_input(&mut self) {
        while let Ok(input) = self.input.try_recv() {
            if self.layout != LayoutMode::Docked || !matches!(self.phase, Phase::Decided) {
                continue;
            }
            let map = self.docked.map;
            let before = self.camera;
            let now = self.now_ms();
            let applied = self.controller.apply(input, &mut self.camera, map, now);
            self.pointer.note(&applied);
            self.dirty = true;
            if applied.moved || applied.fit {
                // User input stops a flight at once (#129).
                let now = self.now_ms();
                self.session.nav_user_moved(&before, now);
            }
            if applied.focus {
                selftest::focus_window(&self.window);
            }
            if applied.fit {
                self.reframe();
            }
            if (applied.moved || applied.fit) && !self.user_camera {
                self.user_camera = true;
                self.update_wake();
            }
        }
    }

    /// Applies the events the page forwarded since the last frame, in
    /// arrival order (overlay layout, #12), through the same controller the
    /// docked map's native input uses. Anything that arrives while the
    /// map cannot use it (self-test, docked layout, stalled frame, no
    /// renderer) is dropped rather than replayed later in one burst. Only
    /// input that moves the camera stops the orbit: passing the pointer over
    /// the map on the way to a panel does not.
    fn handle_forwarded(&mut self) {
        self.forwarded.drain(&mut self.drained);
        let usable = self.layout == LayoutMode::Overlay
            && matches!(self.phase, Phase::Decided)
            && !self.stalled
            && (self.map.is_some() || self.pointer_without_map());
        if !usable || self.drained.is_empty() {
            return;
        }
        // The same controller as the docked map's native input, with the
        // whole window as the map.
        let (w, h) = self.surface_size();
        let full = crate::layout::PxRect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        };
        // The area the panels leave, when the inspector covers part of it.
        let inset = self.map_rect((w, h));
        let full = if inset.is_empty() { full } else { inset };
        let mut moved = false;
        let mut fit = false;
        let before = self.camera;
        for s in &self.drained {
            for input in map_inputs(&s.msg) {
                let applied = self
                    .controller
                    .apply(input, &mut self.camera, full, s.t_rust);
                self.pointer.note(&applied);
                moved |= applied.moved;
                fit |= applied.fit;
            }
        }
        if moved || fit {
            // User input stops a flight at once (#129).
            let now = self.now_ms();
            self.session.nav_user_moved(&before, now);
        }
        if fit {
            self.reframe();
        }
        if (moved || fit) && !self.user_camera {
            self.user_camera = true;
            self.update_wake();
        }
    }

    /// Moves the orbiting camera to this moment, until the user takes over.
    fn update_orbit(&mut self) {
        let Some(renderer) = self.renderer() else {
            return;
        };
        if !self.options.no_orbit && !self.user_camera && !self.repo_open() {
            let size = renderer.size();
            let (min, max) = self.bounds;
            self.camera = orbit_camera(
                self.started.elapsed().as_secs_f64(),
                min,
                max,
                size.width,
                size.height,
            );
            let surface = (size.width, size.height);
            let overlay_map = self.map_rect(surface);
            if self.layout == LayoutMode::Docked {
                frame_in_rect(&mut self.camera, min, max, surface, self.docked.map);
            } else if !overlay_map.is_empty() {
                frame_in_rect(&mut self.camera, min, max, surface, overlay_map);
            }
        }
    }

    /// Selects what the camera sees (timed for the frame log), then runs
    /// `render` with the map, the camera and the clock time the frame's
    /// animated values are sampled at.
    fn select_and_render<T>(
        &mut self,
        render: impl FnOnce(&mut MapRenderer, &MapCamera, f64) -> T,
    ) -> Option<T> {
        let map = self.map.as_mut()?;
        let clock = self.forwarded.clock();
        self.sampled_ms = clock.now_ms();
        let select_ms = map.prepare(&self.camera);
        if let Some(span) = self.span.as_mut() {
            span.select_ms = select_ms;
            // Skipped passes too: their acquire may be the wait (#50).
            span.acquire_start = Some(clock.now_ms());
        }
        Some(render(map, &self.camera, self.sampled_ms))
    }

    /// Bookkeeping after the renderer ran: frame log, counters, stall.
    fn after_render(&mut self, stats: &FrameStats, surface_acquire_ms: f64) {
        if let Some(span) = self.span.as_mut() {
            span.acquire_ms = stats.acquire_ms;
            span.encode_ms = stats.cpu_encode_ms;
            span.present_ms = stats.present_ms;
            span.surface_acquire_ms = surface_acquire_ms;
            span.skipped = stats.skipped.map(|k| skip_name(k).to_owned());
        }
        if stats.skipped.is_none() {
            self.frame_rate_tick(self.now_ms());
            self.frames.fetch_add(1, Ordering::Relaxed);
        }
        self.frame_log.note_frame(
            stats.skipped.is_none(),
            matches!(
                stats.skipped,
                Some(FrameSkip::Occluded | FrameSkip::ZeroSize)
            ),
            stats.skipped == Some(FrameSkip::Timeout),
        );
        // Drawing again does not help until the window is resized.
        self.stalled = matches!(
            stats.skipped,
            Some(FrameSkip::SurfaceLost | FrameSkip::Oversize)
        );
        if let Some(report) = self.report.as_mut() {
            report.counter.record(stats);
        }
        if stats.skipped.is_none() {
            self.note_first_frame();
        }
    }

    /// One frame on the main thread: acquire, draw, present.
    fn draw(&mut self) {
        self.update_orbit();
        if let Some(stats) = self.select_and_render(|m, camera, now| m.draw(camera, now).render) {
            if stats.skipped.is_none() {
                self.frame_shown();
            }
            self.after_render(&stats, 0.0);
        }
    }

    /// A frame was drawn: it shows the change and the animated values of
    /// its sample time, so the cap counts it. (The map retires finished
    /// animations itself when it draws.)
    fn frame_shown(&mut self) {
        self.dirty = false;
        self.pacer.mark_drawn(self.sampled_ms);
        // The zoom level is judged as a frame is drawn: highways follow it
        // even when this is the last frame before the loop goes idle (#454).
        self.repo_grain();
    }

    fn renderer(&self) -> Option<&Renderer> {
        self.map.as_ref().map(MapRenderer::renderer)
    }

    fn renderer_mut(&mut self) -> Option<&mut Renderer> {
        self.map.as_mut().map(MapRenderer::renderer_mut)
    }

    /// Whether a map animation still runs at `now_ms`.
    fn animating(&self, now_ms: f64) -> bool {
        self.map
            .as_ref()
            .is_some_and(|m| m.animations().active(now_ms))
    }

    /// `--overlay-check`: one line each time the shell goes idle, so a
    /// tester can see the redraw count stop rising (#105).
    fn log_idle(&mut self) {
        if self.report.is_none() || !matches!(self.phase, Phase::Decided) || self.moving() {
            return;
        }
        let total = self.frames.load(Ordering::Relaxed);
        if self.idle_logged != Some(total) {
            self.idle_logged = Some(total);
            eprintln!("atlas-app: idle, nothing moves; {total} frames drawn in total");
        }
    }

    /// Whether to draw (or, threaded, ask for another texture): something
    /// changed (resize, layout, input), an animation runs, the scene moves
    /// (orbit, bench, self-test) or input arrived lately; and the frame-rate
    /// cap allows a frame now. When false nothing is drawn (SDD 18.5
    /// "Idle"); without this the threads' own wake-ups would keep drawing.
    fn frame_wanted(&self) -> bool {
        self.moving() && self.pacer.ready(self.now_ms())
    }

    /// Something wants a frame, whether or not the frame-rate cap allows
    /// one now.
    fn moving(&self) -> bool {
        self.dirty
            || self.animating(self.now_ms())
            || self.wake.load(Ordering::Relaxed)
            || self.forwarded.since_last_push_ms() < INPUT_FRAMES_FOR_MS
    }

    /// One pass of the threaded loop (the default, #50, decision 0025): take what the
    /// swap-chain thread finished, draw into a texture it acquired and send
    /// it back to present, then ask for the next one. Never waits.
    fn draw_threaded(&mut self) {
        let now = self.now_ms();
        let mut ready = None;
        loop {
            let done = match self.surface.as_ref().map(SurfaceThread::try_done) {
                Some(Ok(Some(done))) => done,
                Some(Ok(None)) | None => break,
                Some(Err(_)) => {
                    self.lose_surface_thread();
                    return;
                }
            };
            match done {
                Done::Presented { reconfigure, .. } => {
                    if reconfigure && let Some(r) = self.renderer_mut() {
                        r.reconfigure();
                    }
                    if let Some(size) = self.pipeline.presented() {
                        self.apply_surface_resize(size);
                    }
                }
                Done::Acquired { acquired, wait_ms } => match self.pipeline.acquired() {
                    OnAcquired::Draw => ready = Some((acquired, wait_ms)),
                    OnAcquired::DiscardAndResize(size) => {
                        drop(acquired);
                        self.apply_surface_resize(size);
                    }
                },
            }
        }
        if let Some((acquired, wait_ms)) = ready {
            self.draw_acquired(acquired, wait_ms, now);
        }
        // A minimised window has no size: nothing to acquire for.
        let drawable = self
            .renderer()
            .is_some_and(|r| r.size().width > 0 && r.size().height > 0);
        if !self.stalled && drawable && self.pipeline.may_acquire(now, self.frame_wanted()) {
            let link = self.renderer().and_then(Renderer::surface_link);
            let sent = match (link, self.surface.as_ref()) {
                (Some(link), Some(t)) => t.send(Job::Acquire(link)),
                _ => false,
            };
            if sent {
                self.pipeline.sent_acquire();
            } else {
                self.lose_surface_thread();
            }
        }
    }

    fn draw_acquired(&mut self, acquired: AcquiredSurface, wait_ms: f64, now: f64) {
        if self.stalled {
            drop(acquired);
            if let Some(size) = self.pipeline.skipped(now, false) {
                self.apply_surface_resize(size);
            }
            return;
        }
        self.update_orbit();
        let Some((mut stats, frame)) = self.select_and_render(|m, camera, now| {
            let (stats, frame) = m.draw_acquired(acquired, camera, now);
            (stats.render, frame)
        }) else {
            let _ = self.pipeline.skipped(now, false);
            return;
        };
        match frame {
            Some(frame) => {
                let clock = Instant::now();
                // This frame shows the change; ask for more only if still wanted.
                self.frame_shown();
                let next = !frame.needs_reconfigure() && self.frame_wanted();
                let link = self.renderer().and_then(Renderer::surface_link);
                let sent = match (link, self.surface.as_ref()) {
                    (Some(link), Some(t)) => t.send(Job::Present {
                        link,
                        frame,
                        acquire_next: next,
                    }),
                    _ => false,
                };
                stats.present_ms = ms(clock.elapsed());
                if sent {
                    self.pipeline.sent_present(next);
                } else {
                    self.lose_surface_thread();
                }
            }
            None => {
                // Back off unless the surface was just fixed (reconfigured or
                // recreated): a hidden, minimised or timed-out surface must
                // not make the threads spin.
                let back_off = !matches!(
                    stats.skipped,
                    Some(FrameSkip::Reconfigured | FrameSkip::Recreated)
                );
                if let Some(size) = self.pipeline.skipped(now, back_off) {
                    self.apply_surface_resize(size);
                }
            }
        }
        self.after_render(&stats, wait_ms);
    }

    /// The swap-chain thread is gone (it cannot normally end while the
    /// window is open): carry on drawing on the main thread.
    fn lose_surface_thread(&mut self) {
        if self.surface.take().is_some() {
            eprintln!("atlas-app: the surface thread stopped; drawing on the main thread");
            self.frame_log
                .set_surface_thread("lost: stopped during the run, then main thread".to_owned());
        }
        // A resize that waited is applied now; the next frame redraws.
        if let Some(size) = self.pipeline.pending_resize() {
            self.apply_surface_resize(size);
        }
        self.pipeline = Pipeline::default();
        self.dirty = true;
    }

    /// Applies a window size to the renderer (the pipeline is idle).
    fn apply_surface_resize(&mut self, (width, height): (u32, u32)) {
        if let Some(r) = self.renderer_mut() {
            r.resize(PhysicalSize::new(width, height));
        }
    }

    /// Stops the swap-chain thread before the renderer and window go:
    /// the one bounded wait on it, so no acquire is left blocked on a
    /// surface whose window is being destroyed.
    fn stop_surface_thread(&mut self) {
        if let Some(mut t) = self.surface.take()
            && !t.shutdown(SURFACE_SHUTDOWN_LIMIT)
        {
            eprintln!(
                "atlas-app: the surface thread did not finish within {} ms at shutdown",
                SURFACE_SHUTDOWN_LIMIT.as_millis()
            );
            // It is still inside an acquire on this surface: do not tear the
            // device and surface down under it. The process is exiting, so
            // leaking the renderer costs nothing.
            if let Some(m) = self.map.take() {
                std::mem::forget(m);
            }
        }
    }

    fn window_event(&mut self, event: &WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested { .. })
            && let Some(bench) = self.shell_frame.as_mut()
        {
            let action = bench
                .driver
                .abort("the window was closed during the run".to_owned());
            self.apply_bench(action);
            return;
        }
        let new_size = match event {
            WindowEvent::Resized(size) => Some(*size),
            WindowEvent::ScaleFactorChanged { new_inner_size, .. } => Some(*new_inner_size),
            _ => None,
        };
        let Some(size) = new_size else {
            return;
        };
        // A move between displays sends ScaleFactorChanged and then Resized
        // with the same size: act on the first only.
        // Against the pending size too, or a resize back to the renderer's
        // current size while another waits would be lost (#50).
        let changed = match &self.map {
            Some(_) => self.stalled || self.surface_size() != (size.width, size.height),
            None => true,
        };
        if !changed {
            return;
        }
        if self.surface.is_some() {
            // With the swap-chain thread, only when no texture is out (#50).
            if let Some(now) = self.pipeline.request_resize((size.width, size.height)) {
                self.apply_surface_resize(now);
            }
        } else if let Some(r) = self.renderer_mut() {
            r.resize(PhysicalSize::new(size.width, size.height));
        }
        self.dirty = true;
        self.camera.set_viewport(size.width, size.height);
        self.stalled = false;
        if let (Some(bench), Some(map)) = (self.shell_frame.as_mut(), self.map.as_ref())
            && let Some(action) = bench.driver.resized(map)
        {
            self.apply_bench(action);
            return;
        }
        if self.layout == LayoutMode::Docked {
            self.refresh_docked_rects();
            if !self.user_camera {
                self.reframe();
            }
            self.place_docked_webviews();
        }
        if let Some(report) = self.report.as_mut() {
            report.counter.resizes += 1;
        }
        // Draw at once so the map keeps up with the webviews while the user
        // drags the window edge.
        self.frame();
    }
}
