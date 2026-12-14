//! The windowed run: a winit window of an exact physical size, presenting
//! without vsync where the surface allows it.

use std::sync::Arc;

use anyhow::Result;
use atlas_render::{
    FrameSkip, MapRenderer, PhysicalSize, PresentModePref, RenderTarget, Renderer, RendererOptions,
};
use atlas_scene::DiffBatch;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use super::features::FeatureSet;
use super::gate::{Facts, ModeRun, Outcome, Samples};
use super::{
    Pass, PassOptions, Step, adapter_of, close_facts, configure, facts_of, load_map, start_failure,
    two_d_cameras,
};
use crate::quality::render_info;

struct Running {
    id: WindowId,
    window: Arc<Window>,
    map: MapRenderer,
    pass: Pass,
    facts: Facts,
    /// The 3D pass's samples while the 2D pass runs.
    first: Option<Samples>,
}

struct App<'a> {
    batches: &'a [&'a DiffBatch],
    /// The seeded highways, drawn when the features ask (#437).
    ribbons: &'a [atlas_scene::ribbons::Ribbon],
    features: FeatureSet,
    extent: (u32, u32),
    frames: u32,
    /// The size asked for on the command line.
    requested: (u32, u32),
    /// Requested size, then the size the window really has.
    size: (u32, u32),
    running: Option<Running>,
    quality: Option<atlas_render::RenderQuality>,
    result: Option<Result<ModeRun>>,
    run: Option<ModeRun>,
    /// An error that must fail the suite (no adapter while one is required).
    fatal: Option<anyhow::Error>,
}

impl App<'_> {
    fn finish(&mut self, event_loop: &ActiveEventLoop, outcome: Outcome) {
        if let Some(mut run) = self.run.take() {
            run.outcome = outcome;
            if let Some(r) = self.running.as_mut() {
                let mut facts = r.facts.clone();
                close_facts(&mut facts, &r.map, &mut run.notes);
                run.facts = Some(facts);
            }
            self.result = Some(Ok(run));
        }
        self.running = None;
        event_loop.exit();
    }

    fn abort(&mut self, event_loop: &ActiveEventLoop, why: String) {
        eprintln!("window: {why}");
        if self.run.is_none() {
            self.run = Some(ModeRun::aborted(why.clone()));
        }
        // An abandoned 2D pass leaves the measured 3D pass standing.
        if let Some(first) = self.running.as_mut().and_then(|r| r.first.take()) {
            if let Some(run) = self.run.as_mut() {
                run.notes.push(format!("2D pass not measured: {why}"));
            }
            self.finish(event_loop, Outcome::Measured(first));
            return;
        }
        self.finish(event_loop, Outcome::Aborted(why));
    }

    fn open(&self, event_loop: &ActiveEventLoop, decorated: bool) -> Result<Arc<Window>, String> {
        let attrs = Window::default_attributes()
            .with_title("Atlas frame benchmark")
            .with_inner_size(winit::dpi::PhysicalSize::new(self.size.0, self.size.1))
            .with_resizable(false)
            .with_decorations(decorated);
        event_loop
            .create_window(attrs)
            .map(Arc::new)
            .map_err(|e| format!("could not create the window: {e}"))
    }

    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let want = self.size;
        let got = |w: &Window| {
            let s = w.inner_size();
            (s.width, s.height)
        };
        let mut window = self.open(event_loop, true)?;
        let mut borderless = false;
        let mut notes = Vec::new();
        if got(&window) != want {
            let first = got(&window);
            drop(window);
            window = self.open(event_loop, false)?;
            borderless = true;
            if got(&window) != want {
                let actual = got(&window);
                notes.push(format!(
                    "The display could not give a {}x{} physical-pixel window (decorated: {}x{}, \
                     borderless: {}x{}). The window was measured at {}x{} physical pixels; \
                     that is not the gate size, so it has no gate verdict.",
                    want.0, want.1, first.0, first.1, actual.0, actual.1, actual.0, actual.1
                ));
            }
        }
        let want = got(&window);
        if want.0 == 0 || want.1 == 0 {
            return Err("the window has zero size".into());
        }
        self.size = want;
        let quality = self.features.quality(self.quality);
        let options = RendererOptions {
            present_mode: PresentModePref::NoVsync,
            quality,
            ..RendererOptions::default()
        };
        let renderer = match Renderer::new_blocking(
            RenderTarget::Window(window.clone()),
            PhysicalSize::new(want.0, want.1),
            options,
        ) {
            Ok(r) => r,
            Err(e) => match start_failure("window", &e) {
                Ok(run) => {
                    let why = match &run.outcome {
                        Outcome::Aborted(why) => why.clone(),
                        Outcome::Measured(_) => format!("the renderer did not start: {e}"),
                    };
                    self.run = Some(run);
                    return Err(why);
                }
                Err(fatal) => {
                    let why = fatal.to_string();
                    self.fatal = Some(fatal);
                    return Err(why);
                }
            },
        };
        // The configured surface, in physical pixels (decision 0002), is
        // what is measured.
        let surface = renderer.size();
        let want = (surface.width, surface.height);
        self.size = want;
        let adapter = adapter_of(renderer.adapter_info());
        let present = renderer
            .present_mode()
            .map_or_else(|| "unknown".to_string(), |m| format!("{m:?}"));
        eprintln!(
            "window: {} ({}, {}), present mode {present}, {}x{} physical px{}",
            adapter.name,
            adapter.backend,
            adapter.device_type,
            want.0,
            want.1,
            if borderless { ", borderless" } else { "" }
        );
        let mut map = load_map(renderer, self.batches.iter().copied())?;
        configure(&mut map, &self.features, self.ribbons);
        let facts = facts_of(&map);
        self.run = Some(ModeRun {
            adapter: Some(adapter),
            present_mode: Some(present),
            surface: Some(want),
            borderless,
            timestamps: false,
            render: Some(render_info(map.renderer(), Some(quality))),
            notes,
            facts: None,
            two_d: None,
            outcome: Outcome::Aborted(String::new()),
        });
        window.request_redraw();
        self.running = Some(Running {
            id: window.id(),
            window,
            map,
            pass: Pass::with_options(
                super::cameras(self.extent, want, self.frames),
                false,
                PassOptions {
                    pick: self.features.pick,
                    observe_governor: true,
                },
            ),
            facts,
            first: None,
        });
        Ok(())
    }
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_some() || self.result.is_some() {
            return;
        }
        event_loop.set_control_flow(ControlFlow::Poll);
        if let Err(why) = self.start(event_loop) {
            self.abort(event_loop, why);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // Events still queued for a window dropped in `start` (the decorated
        // try before the borderless one) are not about this run.
        if self.running.as_ref().is_none_or(|r| r.id != id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                self.abort(event_loop, "the window was closed during the run".into());
            }
            WindowEvent::Occluded(true) => self.abort(
                event_loop,
                "the window was minimised or covered during the run; no frames are recorded \
                 from a hidden window"
                    .into(),
            ),
            // Before measuring starts the window manager may still settle
            // the size: adopt it, say so, and warm up again at that size.
            WindowEvent::Resized(s)
                if (s.width, s.height) != self.size
                    && s.width > 0
                    && s.height > 0
                    && self.running.as_ref().is_some_and(|r| !r.pass.measuring()) =>
            {
                let requested = self.requested;
                let Some(r) = self.running.as_mut() else {
                    return;
                };
                r.map
                    .renderer_mut()
                    .resize(PhysicalSize::new(s.width, s.height));
                let surface = r.map.renderer().size();
                let size = (surface.width, surface.height);
                self.size = size;
                let cams = super::cameras(self.extent, size, self.frames);
                r.pass.restart(if r.first.is_some() {
                    two_d_cameras(&cams)
                } else {
                    cams
                });
                if let Some(run) = self.run.as_mut() {
                    run.surface = Some(size);
                    if size != requested {
                        run.notes.push(format!(
                            "The window manager set the window to {}x{} physical pixels instead \
                             of the requested {}x{}; it was measured at that size, which has no \
                             gate verdict.",
                            size.0, size.1, requested.0, requested.1
                        ));
                    }
                }
                eprintln!(
                    "window: resized to {}x{} before measuring; warming up again",
                    size.0, size.1
                );
                r.window.request_redraw();
            }
            WindowEvent::Resized(s) if (s.width, s.height) != self.size => {
                let why = format!(
                    "the window was resized to {}x{} physical pixels during the run",
                    s.width, s.height
                );
                self.abort(event_loop, why);
            }
            WindowEvent::RedrawRequested => {
                let Some(r) = self.running.as_mut() else {
                    return;
                };
                let window = r.window.clone();
                let step = r.pass.step(&mut r.map, || window.pre_present_notify());
                let measuring = r.pass.measuring();
                match step {
                    Step::Drawn => window.request_redraw(),
                    Step::Done => {
                        let samples = r.pass.take_samples();
                        if r.first.is_some() {
                            // The 2D pass is over.
                            let first = r.first.take().unwrap_or_default();
                            if let Some(run) = self.run.as_mut() {
                                run.two_d = Some(samples);
                            }
                            self.finish(event_loop, Outcome::Measured(first));
                        } else if self.features.two_d {
                            // On to the 2D map, warmed up again like the 3D.
                            r.first = Some(samples);
                            r.map.animations_mut().set_flat(1.0);
                            let cams = super::cameras(self.extent, self.size, self.frames);
                            r.pass.restart(two_d_cameras(&cams));
                            eprintln!("window: 3D pass done; flying the path in 2D");
                            window.request_redraw();
                        } else {
                            self.finish(event_loop, Outcome::Measured(samples));
                        }
                    }
                    Step::Failed(e) => self.abort(event_loop, e),
                    Step::Skipped(skip) => match skip {
                        FrameSkip::Occluded | FrameSkip::ZeroSize => self.abort(
                            event_loop,
                            format!(
                                "the surface reported {skip:?}: the window is hidden or \
                                 minimised; no frames are recorded from a hidden window"
                            ),
                        ),
                        FrameSkip::Reconfigured | FrameSkip::Recreated | FrameSkip::Timeout
                            if !measuring =>
                        {
                            window.request_redraw();
                        }
                        other => self.abort(
                            event_loop,
                            format!("the surface skipped a frame ({other:?}) during the run"),
                        ),
                    },
                }
            }
            _ => {}
        }
    }
}

/// Runs the windowed capture. Returns an aborted run when no window can be
/// opened (no display) or the run was abandoned. Fails only when no adapter
/// is found while `ATLAS_REQUIRE_ADAPTER=1`.
pub fn run_window(
    batches: &[&DiffBatch],
    ribbons: &[atlas_scene::ribbons::Ribbon],
    extent: (u32, u32),
    frames: u32,
    size: (u32, u32),
    quality: Option<atlas_render::RenderQuality>,
    features: &FeatureSet,
) -> Result<ModeRun> {
    // winit panics instead of failing when a system library such as
    // libxkbcommon-x11 is missing; report that like a missing display.
    let created = std::panic::catch_unwind(EventLoop::new);
    let event_loop = match created {
        Ok(Ok(l)) => l,
        Ok(Err(e)) => {
            let why = format!("no window could be opened: {e}");
            eprintln!("window: {why}");
            return Ok(ModeRun::aborted(why));
        }
        Err(_) => {
            let why = "no window could be opened: the windowing library panicked (see above)";
            eprintln!("window: {why}");
            return Ok(ModeRun::aborted(why));
        }
    };
    let mut app = App {
        batches,
        ribbons,
        features: *features,
        extent,
        frames,
        requested: size,
        size,
        quality,
        running: None,
        result: None,
        run: None,
        fatal: None,
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        return Ok(ModeRun::aborted(format!(
            "the window event loop failed: {e}"
        )));
    }
    if let Some(fatal) = app.fatal {
        return Err(fatal);
    }
    app.result.unwrap_or_else(|| {
        Ok(ModeRun::aborted(
            "the window event loop ended without a run",
        ))
    })
}
