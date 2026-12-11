//! The Tauri glue: window, webviews, renderer, the start-up layout decision
//! and the main-thread render loop.
//!
//! Threads (SDD 18.6): the window, the renderer and every frame live on the
//! main thread. The state is built in `setup` (main thread), handed to the
//! run-loop callback through a channel and never touched anywhere else. A
//! small timer thread only wakes the event loop; it never renders.
//!
//! Start-up (#13): the layout is forced (`--layout`, `ATLAS_LAYOUT`) or
//! decided by the compositing self-test, which runs after the first frame
//! and never before it. While it runs the map is one solid colour and the
//! page shows one test patch; a capture of the window says whether the page
//! composites over the map. Docked layout replaces the full-window webview
//! with two opaque child webviews beside the map, and the map then takes
//! native pointer and key input (decision 0009).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use atlas_render::{
    BuildingBatch, FrameSkip, MapCamera, PhysicalSize, PresentModePref, RenderTarget, Renderer,
    RendererOptions,
};
use tauri::utils::config::WindowConfig;
use tauri::webview::{Color, PageLoadEvent, PageLoadPayload, WebviewBuilder};
use tauri::window::WindowBuilder;
use tauri::{RunEvent, Webview, WebviewWindowBuilder, Window, WindowEvent, Wry};

use crate::args::{Layering, Options};
use crate::input_plugin::InputPluginBuilder;
use crate::layout::{
    DockedRects, LAYOUT_ENV, LayoutChoice, LayoutMode, PlatformFacts, ResolvedSetting,
    SelfTestOutcome, decide_auto, docked_rects, forced_choice, resolve_setting,
};
use crate::native_input::{MapController, MapInput, frame_in_rect};
use crate::orbit::orbit_camera;
use crate::overlay_check::{FrameCounter, OverlayFacts};
use crate::scene::demo_scene;
use crate::selftest::{self, CAPTURE_DELAYS_MS, CaptureError, CapturePolicy, MAP_COLOUR, classify};
use crate::webui::{PageConfig, Region};

/// Label of the one window in `tauri.conf.json`.
const MAIN_WINDOW: &str = "main";
/// How often the timer thread wakes the event loop. With vsync the frame
/// rate is paced by presenting, so this only needs to be at least the
/// display rate of a common monitor.
const WAKE_INTERVAL: Duration = Duration::from_millis(8);
/// How often `--overlay-check` prints frame counts.
const REPORT_INTERVAL: Duration = Duration::from_secs(5);
/// The self-test gives up when it has no readable capture this long after
/// it started (page never loaded, window occluded or minimised so no frame
/// is presented, captures keep failing).
const SELF_TEST_DEADLINE: Duration = Duration::from_secs(5);
/// Solid frames presented before the first capture, so the map really
/// shows the test colour on screen.
const SOLID_FRAMES_BEFORE_CAPTURE: u32 = 2;
/// Background of the docked webviews before their page paints: the Night
/// panel colour, so no white flash shows beside the map.
const DOCKED_BACKGROUND: Color = Color(0x0F, 0x17, 0x2B, 0xFF);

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
    /// `None` when the renderer did not start; the webviews still work.
    renderer: Option<Renderer>,
    batches: Vec<BuildingBatch>,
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
    rail: Option<Webview<Wry>>,
    inspector: Option<Webview<Wry>>,
    docked: DockedRects,
    input: mpsc::Receiver<MapInput>,
    controller: MapController,
    /// The user moved the camera: the orbit stops for good.
    user_camera: bool,
    /// Tells the timer thread whether frames are needed without events.
    wake: Arc<AtomicBool>,
    first_frame: Option<Instant>,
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
pub fn run(options: Options) {
    let started = Instant::now();
    let resolved = resolve_setting(options.layout, std::env::var(LAYOUT_ENV).ok().as_deref());
    if let Some(warning) = &resolved.warning {
        eprintln!("atlas-app: {warning}");
    }
    let (state_tx, state_rx) = mpsc::channel::<MainThreadState>();
    let (input_tx, input_rx) = mpsc::channel::<MapInput>();
    let wake = Arc::new(AtomicBool::new(true));
    let setup_wake = wake.clone();
    let mut app = tauri::Builder::default()
        .setup(move |app| {
            let state = setup(
                app.handle(),
                options,
                &resolved,
                started,
                input_rx,
                setup_wake,
            )?;
            // The receiver lives in the run-loop callback below, which is
            // alive for the whole run, so this send cannot fail.
            let _ = state_tx.send(state);
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("atlas-app: could not start Tauri: {e}");
            std::process::exit(1);
        });
    // Native pointer, wheel and key events for the docked map.
    app.wry_plugin(InputPluginBuilder::new(input_tx));

    let running = Arc::new(AtomicBool::new(true));
    spawn_waker(app.handle().clone(), running.clone(), wake);

    let mut state: Option<MainThreadState> = None;
    app.run(move |_handle, event| {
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
            RunEvent::WindowEvent { label, event, .. } if label == MAIN_WINDOW => {
                if let Some(s) = state.as_mut() {
                    s.window_event(&event);
                }
                // Drop the renderer, and with it the surface, while the
                // native window still exists.
                if matches!(
                    event,
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                ) {
                    state = None;
                }
            }
            RunEvent::Exit => running.store(false, Ordering::Relaxed),
            _ => {}
        }
    });
}

/// Wakes the event loop at a steady rate while `wake` is set, so
/// `MainEventsCleared` keeps coming while the camera moves or the self-test
/// waits. Runs nothing on its own thread but the wake-up.
fn spawn_waker(handle: tauri::AppHandle<Wry>, running: Arc<AtomicBool>, wake: Arc<AtomicBool>) {
    let spawned = thread::Builder::new()
        .name("atlas-wake".into())
        .spawn(move || {
            while running.load(Ordering::Relaxed) {
                thread::sleep(WAKE_INTERVAL);
                if wake.load(Ordering::Relaxed) && handle.run_on_main_thread(|| {}).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("atlas-app: no wake-up thread, the scene will only move on events: {e}");
    }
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
    options: Options,
    resolved: &ResolvedSetting,
    started: Instant,
    input: mpsc::Receiver<MapInput>,
    wake: Arc<AtomicBool>,
) -> Result<MainThreadState, Box<dyn std::error::Error>> {
    let config = main_window_config(handle)?;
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
        Plan::SelfTest(_) => PageConfig::self_test(options.debug_opaque_page),
        Plan::Decided(choice) => {
            PageConfig::decided(choice, Region::Full, options.debug_opaque_page)
        }
    };

    let (window, renderer, overlay, plan) = match options.layering {
        Layering::Child => {
            let window = WindowBuilder::from_config(handle, &config)?.build()?;
            // The map's surface first, so its layer or swap chain exists
            // before any webview is added above it.
            let renderer = start_renderer(&window);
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
                    Some(window.add_child(builder, tauri::PhysicalPosition::new(0, 0), size)?)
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
            let window = webview_window.as_ref().window();
            let overlay: Webview<Wry> = webview_window.as_ref().clone();
            let renderer = start_renderer(&window);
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

    let scene = demo_scene();
    let mut batches = Vec::new();
    let size = window.inner_size()?;
    let mut renderer = renderer;
    if let Some(r) = renderer.as_mut() {
        let buffer = r.upload_instances(&scene.instances);
        batches = scene
            .batches
            .iter()
            .map(|(origin, range)| BuildingBatch {
                buffer,
                origin: *origin,
                instances: range.clone(),
            })
            .collect();
    }
    let camera = orbit_camera(0.0, scene.min, scene.max, size.width, size.height);
    let scale = window.scale_factor().unwrap_or(1.0);

    let mut state = MainThreadState {
        window,
        config,
        options,
        renderer,
        batches,
        bounds: (scene.min, scene.max),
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
        rail: None,
        inspector: None,
        docked: docked_rects(size.width, size.height, scale),
        input,
        controller: MapController::default(),
        user_camera: false,
        wake,
        first_frame: None,
    };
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
    Ok(state)
}

fn start_renderer(window: &Window<Wry>) -> Result<Renderer, Box<dyn std::error::Error>> {
    // Physical pixels, never logical (decision 0002).
    let size = window.inner_size()?;
    let renderer = Renderer::new_blocking(
        RenderTarget::Window(Arc::new(window.clone())),
        PhysicalSize::new(size.width, size.height),
        RendererOptions {
            present_mode: PresentModePref::Vsync,
            ..RendererOptions::default()
        },
    )?;
    Ok(renderer)
}

fn overlay_facts(
    window: &Window<Wry>,
    config: &WindowConfig,
    options: Options,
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
    /// Applies a decided layout: logs it, tells the page, and in docked
    /// layout swaps the full-window webview for the two docked ones.
    fn apply_choice(&mut self, choice: &LayoutChoice) {
        eprintln!("{}", choice.line());
        self.phase = Phase::Decided;
        self.layout = choice.mode;
        let opaque = self.options.debug_opaque_page;
        match choice.mode {
            LayoutMode::Overlay => {
                if self.overlay.is_some() {
                    let script = PageConfig::decided(choice, Region::Full, opaque).update_script();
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
                for region in [Region::Rail, Region::Inspector] {
                    let page = PageConfig::decided(choice, region, opaque);
                    match self.add_docked(region, &page) {
                        Ok(webview) => match region {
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
        }
    }

    fn add_docked(&self, region: Region, page: &PageConfig) -> tauri::Result<Webview<Wry>> {
        let rect = self.region_rect(region);
        let builder = WebviewBuilder::new(region.label(), self.config.url.clone())
            .initialization_script(page.init_script())
            .background_color(DOCKED_BACKGROUND);
        self.window.add_child(
            builder,
            tauri::PhysicalPosition::new(rect.x, rect.y),
            tauri::PhysicalSize::new(rect.width.max(1), rect.height.max(1)),
        )
    }

    fn region_rect(&self, region: Region) -> crate::layout::PxRect {
        match region {
            Region::Rail => self.docked.rail,
            Region::Inspector => self.docked.inspector,
            Region::Full => crate::layout::PxRect {
                x: 0,
                y: 0,
                width: self.docked.map.width + self.docked.rail.width + self.docked.inspector.width,
                height: self.docked.map.height,
            },
        }
    }

    fn surface_size(&self) -> (u32, u32) {
        if let Some(r) = &self.renderer {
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
        self.docked = docked_rects(w, h, scale);
    }

    /// Frames the city for the current layout (the orbit's start, or the
    /// user's "fit everything").
    fn reframe(&mut self) {
        let (w, h) = self.surface_size();
        let (min, max) = self.bounds;
        if self.layout == LayoutMode::Docked {
            frame_in_rect(&mut self.camera, min, max, (w, h), self.docked.map);
        } else {
            self.camera.set_viewport(w, h);
            self.camera.fit(min, max);
        }
    }

    fn update_wake(&self) {
        let orbit = !self.options.no_orbit && !self.user_camera;
        let unsent = self.overlay_script.is_some()
            && (self.overlay_sent_for.is_none()
                || self.overlay_sent_for != loaded_at(&self.overlay_loaded));
        let waiting = matches!(self.phase, Phase::SelfTest(_)) || unsent;
        self.wake.store(orbit || waiting, Ordering::Relaxed);
    }

    fn frame(&mut self) {
        self.flush_overlay_update();
        self.handle_input();
        if let Phase::SelfTest(_) = self.phase {
            self.self_test_frame();
        } else if !self.stalled {
            self.draw();
        }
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
        let Some(renderer) = self.renderer.as_mut() else {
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
            let applied = self.controller.apply(input, &mut self.camera, map);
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

    fn draw(&mut self) {
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        if !self.options.no_orbit && !self.user_camera {
            let size = renderer.size();
            let (min, max) = self.bounds;
            self.camera = orbit_camera(
                self.started.elapsed().as_secs_f64(),
                min,
                max,
                size.width,
                size.height,
            );
            if self.layout == LayoutMode::Docked {
                frame_in_rect(
                    &mut self.camera,
                    min,
                    max,
                    (size.width, size.height),
                    self.docked.map,
                );
            }
        }
        let stats = renderer.render(&self.camera, &self.batches);
        // Drawing again does not help until the window is resized.
        self.stalled = matches!(
            stats.skipped,
            Some(FrameSkip::SurfaceLost | FrameSkip::Oversize)
        );
        if let Some(report) = self.report.as_mut() {
            report.counter.record(&stats);
        }
        if stats.skipped.is_none() {
            self.note_first_frame();
        }
    }

    fn window_event(&mut self, event: &WindowEvent) {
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
        let changed = match &self.renderer {
            Some(r) => self.stalled || r.size() != PhysicalSize::new(size.width, size.height),
            None => true,
        };
        if !changed {
            return;
        }
        if let Some(r) = self.renderer.as_mut() {
            r.resize(PhysicalSize::new(size.width, size.height));
        }
        self.camera.set_viewport(size.width, size.height);
        self.stalled = false;
        if self.layout == LayoutMode::Docked {
            self.refresh_docked_rects();
            if !self.user_camera {
                self.reframe();
            }
            for (region, webview) in [
                (Region::Rail, &self.rail),
                (Region::Inspector, &self.inspector),
            ] {
                let rect = self.region_rect(region);
                if let Some(w) = webview
                    && let Err(e) = w.set_bounds(tauri::Rect {
                        position: tauri::PhysicalPosition::new(rect.x, rect.y).into(),
                        size: tauri::PhysicalSize::new(rect.width.max(1), rect.height.max(1))
                            .into(),
                    })
                {
                    eprintln!(
                        "atlas-app: could not place the {} webview: {e}",
                        region.as_str()
                    );
                }
            }
        }
        if let Some(report) = self.report.as_mut() {
            report.counter.resizes += 1;
        }
        // Draw at once so the map keeps up with the webviews while the user
        // drags the window edge.
        self.frame();
    }
}
