//! The Tauri glue: window, webview, renderer and the main-thread render loop.
//!
//! Threads (SDD 18.6): the window, the renderer, forwarded input, the camera
//! and every frame live on the main thread. The state is built in `setup`
//! (main thread), handed to the run-loop callback through a channel and
//! never touched anywhere else. A small timer thread only wakes the event
//! loop; it never renders. The opt-in WebSocket input transport reads on its
//! own threads and hands events to the main thread (see `input::queue`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use atlas_render::{
    BuildingBatch, FrameSkip, MapCamera, PhysicalSize, PresentModePref, RenderTarget, Renderer,
    RendererOptions,
};
use tauri::utils::config::{Csp, WindowConfig};
use tauri::webview::WebviewBuilder;
use tauri::window::WindowBuilder;
use tauri::{RunEvent, WebviewWindowBuilder, Window, WindowEvent, Wry};

use crate::args::{Layering, Options};
use crate::city::{CityGpu, build_city};
use crate::input::bench::{BENCH_BUILDINGS, Bench, REAL_SECS, SYNTHETIC_PER_KIND};
use crate::input::control::CameraControl;
use crate::input::message::TransportId;
use crate::input::queue::{Clock, InputQueue, Stamped};
use crate::input::transport::{IpcTransport, Transport, WebSocketTransport};
use crate::input::{InputState, add_connect_src, commands, wake_main};
use crate::orbit::orbit_camera;
use crate::overlay_check::{FrameCounter, OverlayFacts};
use crate::scene::demo_scene;

/// Label of the one window in `tauri.conf.json`.
const MAIN_WINDOW: &str = "main";
/// How often the timer thread wakes the event loop. With vsync the frame
/// rate is paced by presenting, so this only needs to be at least the
/// display rate of a common monitor.
const WAKE_INTERVAL: Duration = Duration::from_millis(8);
/// Frames keep coming this long after the last forwarded input, so a move
/// is drawn and presented even when the camera is otherwise still.
const INPUT_FRAMES_FOR_MS: f64 = 500.0;
/// How often `--overlay-check` prints frame counts.
const REPORT_INTERVAL: Duration = Duration::from_secs(5);

/// Seed of the tiled city, as in the renderer's viewer.
const CITY_SEED: u64 = 1;
/// Order in which `--bench input` measures the transports.
const BENCH_ORDER: [TransportId; 3] = [
    TransportId::Invoke,
    TransportId::PostMessage,
    TransportId::WebSocket,
];

/// What is drawn: the small demo city with fixed batches, or the tiled
/// city with level-of-detail selection every frame.
enum Map {
    Demo(Vec<BuildingBatch>),
    City(Box<CityGpu>, Vec<BuildingBatch>),
}

/// Everything the render loop needs. Built and used on the main thread only.
struct MainThreadState {
    renderer: Renderer,
    map: Map,
    bounds: (glam::DVec2, glam::DVec2),
    camera: MapCamera,
    /// Turns until the first forwarded input moves the camera.
    orbit: bool,
    input: Arc<InputQueue>,
    control: CameraControl,
    drained: Vec<Stamped>,
    frames: Arc<AtomicU64>,
    started: Instant,
    /// Set when the last frame skipped for a reason that drawing again will
    /// not fix until the window changes (lost surface, oversize target).
    stalled: bool,
    report: Option<Report>,
}

struct Report {
    since: Instant,
    counter: FrameCounter,
}

/// Starts the shell. Returns when the window is closed.
pub fn run(options: Options) {
    // Built here, on the main thread, so the queue knows which thread that is.
    let queue = Arc::new(InputQueue::new(Clock::new()));
    let frames = Arc::new(AtomicU64::new(0));

    let wanted: Vec<TransportId> = if options.bench {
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

    let mut context = tauri::generate_context!();
    // Only a transport in use may widen the page's connect-src.
    for src in transports.iter().filter_map(|t| t.connect_src()) {
        let security = &mut context.config_mut().app.security;
        for csp in [&mut security.csp, &mut security.dev_csp] {
            if let Some(c) = csp.as_mut() {
                *c = Csp::Policy(add_connect_src(&c.to_string(), &src));
            }
        }
    }

    // A moving camera or a benchmark needs frames all the time. Otherwise
    // frames are needed only while input arrives (see `spawn_waker`).
    let always = !options.no_orbit || options.bench;
    let bench = options.bench.then(|| {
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
    });
    let input_state = InputState::new(queue.clone(), transports, bench);
    if options.bench {
        queue.start_log();
    }

    let (state_tx, state_rx) = mpsc::channel::<MainThreadState>();
    let setup_options = options.clone();
    let setup_queue = queue.clone();
    let app = tauri::Builder::default()
        .manage(input_state)
        .invoke_handler(tauri::generate_handler![
            commands::input_event,
            commands::input_clock,
            commands::input_config,
            commands::input_page_info,
            commands::input_bench_part,
        ])
        .setup(move |app| {
            if let Some(state) = setup(app.handle(), &setup_options, setup_queue, frames)? {
                // The receiver lives in the run-loop callback below, which is
                // alive for the whole run, so this send cannot fail.
                let _ = state_tx.send(state);
            }
            Ok(())
        })
        .build(context)
        .unwrap_or_else(|e| {
            eprintln!("atlas-app: could not start Tauri: {e}");
            std::process::exit(1);
        });

    if let Some((ws, listener)) = ws_listener {
        let handle = app.handle().clone();
        let q = queue.clone();
        if let Err(e) = ws.serve(listener, queue.clone(), move || wake_main(&handle, &q)) {
            eprintln!("atlas-app: the WebSocket input transport did not start: {e}");
        }
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_waker(app.handle().clone(), running.clone(), queue.clone(), always);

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

/// Wakes the event loop at a steady rate so `MainEventsCleared` keeps coming
/// while the camera moves: `always`, or for [`INPUT_FRAMES_FOR_MS`] after the
/// last forwarded input. Waking once per input event was not enough: on
/// Linux (tao on GTK) a drag produced almost no frames. Runs nothing on its
/// own thread but the wake-up; the measured span ends at the enqueue, so
/// this timer is not part of it.
fn spawn_waker(
    handle: tauri::AppHandle<Wry>,
    running: Arc<AtomicBool>,
    input: Arc<InputQueue>,
    always: bool,
) {
    let spawned = thread::Builder::new()
        .name("atlas-wake".into())
        .spawn(move || {
            while running.load(Ordering::Relaxed) {
                thread::sleep(WAKE_INTERVAL);
                let busy = always || input.since_last_push_ms() < INPUT_FRAMES_FOR_MS;
                if busy && handle.run_on_main_thread(|| {}).is_err() {
                    break;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("atlas-app: no wake-up thread, the scene will only move on events: {e}");
    }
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

/// Creates the window and webview in the order `layering` asks for, then the
/// renderer. A renderer failure is reported and the window stays up with the
/// webview only, so the panels can still be checked.
fn setup(
    handle: &tauri::AppHandle<Wry>,
    options: &Options,
    input: Arc<InputQueue>,
    frames: Arc<AtomicU64>,
) -> Result<Option<MainThreadState>, Box<dyn std::error::Error>> {
    let config = main_window_config(handle)?;

    // The webview takes keyboard focus so keys reach the input surface; a
    // webview without focus sends no key events.
    let (window, renderer) = match options.layering {
        Layering::Child => {
            let window = WindowBuilder::from_config(handle, &config)?.build()?;
            // The map's surface first, so its layer or swap chain exists
            // before the webview is added above it.
            let renderer = start_renderer(&window);
            let size = window.inner_size()?;
            let webview = window.add_child(
                WebviewBuilder::from_config(&config).auto_resize(),
                tauri::PhysicalPosition::new(0, 0),
                size,
            )?;
            if let Err(e) = webview.set_focus() {
                eprintln!("atlas-app: could not focus the webview: {e}");
            }
            (window, renderer)
        }
        Layering::Content => {
            let webview_window = WebviewWindowBuilder::from_config(handle, &config)?.build()?;
            if let Err(e) = webview_window.set_focus() {
                eprintln!("atlas-app: could not focus the webview: {e}");
            }
            let window = webview_window.as_ref().window();
            let renderer = start_renderer(&window);
            (window, renderer)
        }
    };

    if options.overlay_check {
        eprintln!(
            "{}",
            facts(
                &window,
                &config,
                options.layering,
                renderer.as_ref().map_err(|e| &**e)
            )
            .line()
        );
    }

    let mut renderer = match renderer {
        Ok(r) => r,
        Err(e) => {
            eprintln!("atlas-app: the renderer did not start, showing the webview only: {e}");
            return Ok(None);
        }
    };

    let buildings = options
        .buildings
        .or(options.bench.then_some(BENCH_BUILDINGS));
    let (map, bounds) = if let Some(n) = buildings {
        let started = Instant::now();
        let city = CityGpu::upload(&mut renderer, build_city(n, CITY_SEED));
        eprintln!(
            "atlas-app: tiled city of {n} buildings ready in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        let bounds = city.bounds();
        (Map::City(Box::new(city), Vec::new()), bounds)
    } else {
        let scene = demo_scene();
        let buffer = renderer.upload_instances(&scene.instances);
        let batches = scene
            .batches
            .iter()
            .map(|(origin, range)| BuildingBatch {
                buffer,
                origin: *origin,
                instances: range.clone(),
            })
            .collect();
        (Map::Demo(batches), (scene.min, scene.max))
    };
    let size = renderer.size();
    let camera = orbit_camera(0.0, bounds.0, bounds.1, size.width, size.height);

    Ok(Some(MainThreadState {
        renderer,
        map,
        bounds,
        camera,
        orbit: !options.no_orbit,
        input,
        control: CameraControl::new(bounds.0, bounds.1),
        drained: Vec::new(),
        frames,
        started: Instant::now(),
        stalled: false,
        report: options.overlay_check.then(|| Report {
            since: Instant::now(),
            counter: FrameCounter::default(),
        }),
    }))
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

fn facts(
    window: &Window<Wry>,
    config: &WindowConfig,
    layering: Layering,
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
        layering: layering.as_str(),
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

impl MainThreadState {
    fn frame(&mut self) {
        if self.stalled {
            // Input that arrives while nothing can be drawn is dropped, not
            // replayed in one burst after the next resize.
            self.input.drain(&mut self.drained);
        } else {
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

    /// Applies every forwarded event that reached the queue since the last
    /// frame, in arrival order. The first one stops the orbit.
    fn apply_input(&mut self) {
        self.input.drain(&mut self.drained);
        let mut moved = false;
        for s in &self.drained {
            moved |= self.control.apply(&mut self.camera, &s.msg);
        }
        // Only input that moves the camera ends the orbit: passing the
        // pointer over the map on the way to a panel does not.
        if moved {
            self.orbit = false;
        }
    }

    fn draw(&mut self) {
        self.apply_input();
        if self.orbit {
            let size = self.renderer.size();
            let (min, max) = self.bounds;
            self.camera = orbit_camera(
                self.started.elapsed().as_secs_f64(),
                min,
                max,
                size.width,
                size.height,
            );
        }
        let stats = match &mut self.map {
            Map::Demo(batches) => self.renderer.render(&self.camera, batches),
            Map::City(city, batches) => {
                city.batches(&self.camera, batches);
                self.renderer.render(&self.camera, batches)
            }
        };
        if stats.skipped.is_none() {
            self.frames.fetch_add(1, Ordering::Relaxed);
        }
        // Drawing again does not help until the window is resized.
        self.stalled = matches!(
            stats.skipped,
            Some(FrameSkip::SurfaceLost | FrameSkip::Oversize)
        );
        if let Some(report) = self.report.as_mut() {
            report.counter.record(&stats);
        }
    }

    fn window_event(&mut self, event: &WindowEvent) {
        let new_size = match event {
            WindowEvent::Resized(size) => Some(*size),
            WindowEvent::ScaleFactorChanged { new_inner_size, .. } => Some(*new_inner_size),
            _ => None,
        };
        // A move between displays sends ScaleFactorChanged and then Resized
        // with the same size: act on the first only.
        if let Some(size) = new_size.filter(|s| {
            self.stalled || self.renderer.size() != PhysicalSize::new(s.width, s.height)
        }) {
            self.renderer
                .resize(PhysicalSize::new(size.width, size.height));
            self.camera.set_viewport(size.width, size.height);
            self.stalled = false;
            if let Some(report) = self.report.as_mut() {
                report.counter.resizes += 1;
            }
            // Draw at once so the map keeps up with the webview while the
            // user drags the window edge.
            self.frame();
        }
    }
}
