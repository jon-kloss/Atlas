//! The Tauri glue: window, webview, renderer and the main-thread render loop.
//!
//! Threads (SDD 18.6): the window, the renderer and every frame live on the
//! main thread. The state is built in `setup` (main thread), handed to the
//! run-loop callback through a channel and never touched anywhere else. A
//! small timer thread only wakes the event loop; it never renders.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use atlas_render::{
    BuildingBatch, FrameSkip, MapCamera, PhysicalSize, PresentModePref, RenderTarget, Renderer,
    RendererOptions,
};
use tauri::utils::config::WindowConfig;
use tauri::webview::WebviewBuilder;
use tauri::window::WindowBuilder;
use tauri::{RunEvent, WebviewWindowBuilder, Window, WindowEvent, Wry};

use crate::args::{Layering, Options};
use crate::orbit::orbit_camera;
use crate::overlay_check::{FrameCounter, OverlayFacts};
use crate::scene::demo_scene;

/// Label of the one window in `tauri.conf.json`.
const MAIN_WINDOW: &str = "main";
/// How often the timer thread wakes the event loop. With vsync the frame
/// rate is paced by presenting, so this only needs to be at least the
/// display rate of a common monitor.
const WAKE_INTERVAL: Duration = Duration::from_millis(8);
/// How often `--overlay-check` prints frame counts.
const REPORT_INTERVAL: Duration = Duration::from_secs(5);

/// Everything the render loop needs. Built and used on the main thread only.
struct MainThreadState {
    renderer: Renderer,
    batches: Vec<BuildingBatch>,
    bounds: (glam::DVec2, glam::DVec2),
    camera: MapCamera,
    orbit: bool,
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
    let (state_tx, state_rx) = mpsc::channel::<MainThreadState>();
    let app = tauri::Builder::default()
        .setup(move |app| {
            if let Some(state) = setup(app.handle(), options)? {
                // The receiver lives in the run-loop callback below, which is
                // alive for the whole run, so this send cannot fail.
                let _ = state_tx.send(state);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("atlas-app: could not start Tauri: {e}");
            std::process::exit(1);
        });

    let running = Arc::new(AtomicBool::new(true));
    // Only a moving camera needs frames without events. A still scene is
    // drawn on window events (resize, expose) only.
    if !options.no_orbit {
        spawn_waker(app.handle().clone(), running.clone());
    }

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
/// while the camera moves. Runs nothing on its own thread but the wake-up.
fn spawn_waker(handle: tauri::AppHandle<Wry>, running: Arc<AtomicBool>) {
    let spawned = thread::Builder::new()
        .name("atlas-wake".into())
        .spawn(move || {
            while running.load(Ordering::Relaxed) {
                thread::sleep(WAKE_INTERVAL);
                if handle.run_on_main_thread(|| {}).is_err() {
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

/// Creates the window and webview in the order `layering` asks for, then the
/// renderer. A renderer failure is reported and the window stays up with the
/// webview only, so the panels can still be checked.
fn setup(
    handle: &tauri::AppHandle<Wry>,
    options: Options,
) -> Result<Option<MainThreadState>, Box<dyn std::error::Error>> {
    let config = main_window_config(handle)?;

    let (window, renderer) = match options.layering {
        Layering::Child => {
            let window = WindowBuilder::from_config(handle, &config)?.build()?;
            // The map's surface first, so its layer or swap chain exists
            // before the webview is added above it.
            let renderer = start_renderer(&window);
            let size = window.inner_size()?;
            window.add_child(
                WebviewBuilder::from_config(&config).auto_resize(),
                tauri::PhysicalPosition::new(0, 0),
                size,
            )?;
            (window, renderer)
        }
        Layering::Content => {
            let webview_window = WebviewWindowBuilder::from_config(handle, &config)?.build()?;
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
                options,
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
    let size = renderer.size();
    let camera = orbit_camera(0.0, scene.min, scene.max, size.width, size.height);

    Ok(Some(MainThreadState {
        renderer,
        batches,
        bounds: (scene.min, scene.max),
        camera,
        orbit: !options.no_orbit,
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

impl MainThreadState {
    fn frame(&mut self) {
        if !self.stalled {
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

    fn draw(&mut self) {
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
        let stats = self.renderer.render(&self.camera, &self.batches);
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
