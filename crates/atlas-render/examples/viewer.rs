//! A viewer over the generated city (story #5), drawn through the tile
//! level-of-detail selection (story #7).
//!
//! ```text
//! cargo run -p atlas-render --example viewer --release -- \
//!     [--buildings N] [--seed S] [--no-vsync] [--frame-cap 30|60|display] \
//!     [--reduced-motion]
//! ```
//!
//! `--buildings` defaults to 1,000,000 and `--seed` to the generator's
//! default seed. A bad value prints the usage and exits with status 2.
//!
//! Controls (SDD 17.2): drag to move, wheel to zoom about the cursor,
//! right-drag to rotate, Shift + right-drag to tilt, W A S D or arrows to
//! move, Q and E to rotate, R and F to tilt, + and - to zoom, Home or middle
//! click to fit everything (zoom stays between street level and twice the
//! fit distance), L to switch lens (Size: a height ramp; then Structure:
//! unit colours; and back), T to switch theme (Night, then Blueprint, and
//! back; #108), 2 to switch between the 3D and the flat 2D map (#115), H to
//! light a highlight set (the files of every seventh module and every 50th
//! file keep their lens colour, the rest dim; Structure lens first when no
//! lens is shown; #348) and H again to clear it, C to cycle the seeded
//! highways (#437: off, then highways at rest, then with direction pulses,
//! which are static arrows with `--reduced-motion`; district highways at
//! Systems level, module highways closer in), Esc
//! to quit. The city is built by the scene
//! worker and drawn through [`MapRenderer`]; a lens switch is a worker
//! message whose diffs the map applies between frames (#106).
//! Buildings carry seeded stand-in symbols, so their facades show floors
//! at Symbols and Code level and fade out further away (#107).
//!
//! Hovering a building, block or plate draws it towards the theme's accent
//! colour; a click (press and release without dragging) selects it, draws
//! it in the accent and names it at the end of the title bar; a click on
//! empty ground clears the selection (#109).
//!
//! The title bar shows the zoom level in force (SDD 4.2), the last frame's
//! building instances (buildings plus merged blocks), draw calls, plates,
//! selection time, the labels placed and their placement time (#111:
//! at most 60 for the level in force, made-up names), and the quality rung
//! the governor draws at (#114: while frames come continuously, it steps
//! bloom and anti-aliasing down when the rate stays below 45 frames per
//! second for two seconds, and back up; each step is also printed). M
//! cycles the quality asked for. Nothing is redrawn
//! while nothing moves (SDD 18.5): a frame is drawn only when input changed
//! the view or an animation of the clock ([`Animations`]) still runs, at most
//! at the `--frame-cap` rate ([`FramePacer`]). The lens switch is a 400 ms
//! tween and the 2D switch a 300 ms one, or cuts with `--reduced-motion`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_render::synthetic::{synthetic_floors, synthetic_ribbons, synthetic_scene};
use atlas_render::viewer::{USAGE, ViewerArgs, ZoomLimits, parse_args};
use atlas_render::{
    FrameCap, FramePacer, FrameSkip, FrameStats, GovernorEvent, LowPower, LowPowerParts,
    LowPowerSetting, MapCamera, MapRenderer, ModeSwitch, MonotonicClock, PhysicalSize, PickMode,
    PickResult, PresentModePref, RenderTarget, Renderer, RendererOptions,
};
use atlas_scene::{LensColour, LensId, LensInput, SceneMsg, SceneSource, SceneWorker, ZoomLevel};
use glam::DVec2;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// The title is refreshed at most this often unless the counts change, so
/// setting it never weighs on frame times.
const TITLE_EVERY: Duration = Duration::from_millis(250);

struct State {
    window: Arc<Window>,
    map: MapRenderer,
    /// Builds lens sets; run on this thread, its diffs applied between
    /// frames.
    worker: SceneWorker,
    source: SceneSource,
    /// The lens the next L switches to.
    next_lens: LensId,
    /// The lens shown, `None` for the city's own heights and unit colours.
    shown_lens: Option<LensId>,
    camera: MapCamera,
    /// 3D or 2D, and the switch between them.
    mode: ModeSwitch,
    bounds: (DVec2, DVec2),
    limits: ZoomLimits,
    cursor: DVec2,
    left_down: bool,
    right_down: bool,
    /// Where the left button went down: a release near it is a click.
    press_at: Option<DVec2>,
    /// The selected item, for the title bar.
    selected: Option<PickResult>,
    hovered: Option<PickResult>,
    next_pick: u64,
    /// Hover answers to tokens below this came before the cursor left.
    hover_cutoff: u64,
    modifiers: ModifiersState,
    last_stats: Option<FrameStats>,
    last_zoom: Option<ZoomLevel>,
    last_title: Instant,
    clock: MonotonicClock,
    pacer: FramePacer,
    /// Low-power mode (#116): `ATLAS_LOW_POWER=on|off|auto`.
    low_power: LowPower,
    /// The view changed since the last frame drawn.
    dirty: bool,
    /// The frame-rate cap held a frame back: draw it at this clock time.
    wake_at: Option<f64>,
    /// Clock time of the last frame drawn, for the quality governor;
    /// `None` after an idle turn or a skipped frame.
    last_frame_ms: Option<f64>,
    /// The last frame asked for the next one at once (an animation runs):
    /// the gap to the next frame is a frame interval. Otherwise input
    /// decides when the next frame comes.
    continuous: bool,
    /// Seeded highways (#437): 0 off, 1 at rest, 2 with pulses.
    ribbon_mode: u8,
    /// The highways of each grain, built on the first C.
    ribbon_sets: Option<[atlas_scene::ribbons::RibbonSet; 2]>,
    /// The grain drawn, 0 districts or 1 modules.
    ribbon_grain: Option<usize>,
}

impl State {
    fn fit(&mut self) {
        let (min, max) = self.bounds;
        self.camera.fit(min, max);
        self.limits.apply(&mut self.camera);
    }

    /// Asks what lies under the cursor (#109). Tokens: even for hovers, odd
    /// for clicks.
    fn pick(&mut self, mode: PickMode) {
        // Off the window (a drag released outside it): nothing to pick.
        if self.cursor.x < 0.0 || self.cursor.y < 0.0 {
            return;
        }
        let px = (self.cursor.x as u32, self.cursor.y as u32);
        self.next_pick += 1;
        let token = self.next_pick * 2 + u64::from(mode == PickMode::Click);
        self.map.pick(px, mode, token);
    }

    /// Takes pick results: a click selects (the ground clears), a hover
    /// highlights. Never waits.
    fn take_picks(&mut self) {
        for (token, result) in self.map.picked() {
            let item = (result != PickResult::Ground).then_some(result);
            if token % 2 == 1 {
                self.selected = item;
                self.map.set_selection(item);
                self.last_title = Instant::now() - TITLE_EVERY;
            } else if token < self.hover_cutoff {
                continue;
            } else if self.hovered != item {
                self.hovered = item;
                self.map.set_hover(item);
            } else {
                continue;
            }
            self.redraw();
        }
    }

    /// The view changed: draw a frame.
    fn redraw(&mut self) {
        self.dirty = true;
        self.window.request_redraw();
    }

    fn on_key(&mut self, key: &Key, event_loop: &ActiveEventLoop) -> bool {
        let step = self.camera.distance * 0.05;
        let centre = self.camera.viewport * 0.5;
        let angle = 5f64.to_radians();
        let tilt = 3f64.to_radians();
        match key {
            Key::Named(NamedKey::Escape) => {
                event_loop.exit();
                return false;
            }
            Key::Named(NamedKey::ArrowUp) => self.camera.pan_view(0.0, step),
            Key::Named(NamedKey::ArrowDown) => self.camera.pan_view(0.0, -step),
            Key::Named(NamedKey::ArrowLeft) => self.camera.pan_view(-step, 0.0),
            Key::Named(NamedKey::ArrowRight) => self.camera.pan_view(step, 0.0),
            Key::Named(NamedKey::Home) => self.fit(),
            Key::Character(c) => match c.as_str() {
                "w" | "W" => self.camera.pan_view(0.0, step),
                "s" | "S" => self.camera.pan_view(0.0, -step),
                "a" | "A" => self.camera.pan_view(-step, 0.0),
                "d" | "D" => self.camera.pan_view(step, 0.0),
                "q" | "Q" => self.camera.rotate(-angle),
                "e" | "E" => self.camera.rotate(angle),
                "r" | "R" => self.camera.set_tilt(self.camera.tilt + tilt),
                "f" | "F" => self.camera.set_tilt(self.camera.tilt - tilt),
                "+" | "=" => self.limits.zoom_about(&mut self.camera, centre, 0.8),
                "-" | "_" => self.limits.zoom_about(&mut self.camera, centre, 1.25),
                "l" | "L" => {
                    let lens = self.lens(self.next_lens);
                    self.shown_lens = Some(self.next_lens);
                    self.next_lens = match self.next_lens {
                        LensId::Size => LensId::Structure,
                        LensId::Structure => LensId::Size,
                    };
                    self.send(SceneMsg::Lens(lens));
                }
                "t" | "T" => self.toggle_theme(),
                "h" | "H" => self.toggle_highlight(),
                "c" | "C" => self.cycle_ribbons(),
                "m" | "M" => {
                    // Cycle the quality asked for (#113, #114): the four
                    // rungs of the governor's ladder, MSAA only, low.
                    let r = self.map.renderer_mut();
                    let want = r.quality().next();
                    let got = r.set_quality(want);
                    println!("quality: {got:?} (asked {want:?}, caps {:?})", r.caps());
                }
                "2" => {
                    let now = self.clock.now_ms();
                    self.mode
                        .toggle(&mut self.camera, self.map.animations_mut(), now);
                    println!("map: {}", if self.mode.is_2d() { "2D" } else { "3D" });
                }
                _ => return false,
            },
            _ => return false,
        }
        self.limits.apply(&mut self.camera);
        true
    }

    /// Switches between Night and Blueprint. The renderer only rewrites its
    /// uniforms; the Size lens (sequential colours) is recoloured by asking
    /// the worker for a lens set in the new theme's ramp. Unit colours are
    /// the same in both themes.
    fn toggle_theme(&mut self) {
        let theme = self.map.renderer().theme().id.toggled().theme();
        self.map.renderer_mut().set_theme(&theme);
        self.worker.set_ramps(theme.ramps());
        if self.shown_lens == Some(LensId::Size) {
            let lens = self.lens(LensId::Size);
            self.send(SceneMsg::Lens(lens));
        }
        println!("theme: {}", theme.id.name());
    }

    /// Cycles the seeded highways (#437): off, at rest, with pulses.
    fn cycle_ribbons(&mut self) {
        use atlas_scene::ribbons::Grain;
        self.ribbon_mode = (self.ribbon_mode + 1) % 3;
        if self.ribbon_sets.is_none() {
            let clock = Instant::now();
            let city = &self.source.city;
            self.ribbon_sets = Some([
                synthetic_ribbons(city, 7, Grain::District),
                synthetic_ribbons(city, 7, Grain::Module),
            ]);
            println!(
                "ribbons: built in {:.0} ms",
                clock.elapsed().as_secs_f64() * 1e3
            );
        }
        self.ribbon_grain = None;
        self.sync_ribbons();
        self.map.set_ribbon_pulses(self.ribbon_mode == 2);
        println!(
            "ribbons: {}",
            ["off", "highways", "highways with pulses"][usize::from(self.ribbon_mode)]
        );
    }

    /// Draws the highways of the grain the zoom level asks for.
    fn sync_ribbons(&mut self) {
        let grain = match (self.ribbon_mode, self.map.zoom_level()) {
            (0, _) => None,
            (_, Some(ZoomLevel::Systems) | None) => Some(0),
            _ => Some(1),
        };
        if grain == self.ribbon_grain {
            return;
        }
        self.ribbon_grain = grain;
        match (grain, &self.ribbon_sets) {
            (Some(g), Some(sets)) => {
                let ribbons = sets[g].ribbons.clone();
                self.map.set_ribbons(&ribbons);
            }
            _ => self.map.set_ribbons(&[]),
        }
    }

    /// Lights a highlight set, or clears it (#348). A highlight needs a
    /// lens: Structure is shown first when none is.
    fn toggle_highlight(&mut self) {
        if self.worker.highlight().is_some() {
            self.send(SceneMsg::Highlight(None));
            self.map.set_highlight_counts(None);
            println!("highlight: off");
            return;
        }
        if self.shown_lens.is_none() {
            let lens = self.lens(LensId::Structure);
            self.shown_lens = Some(LensId::Structure);
            self.next_lens = LensId::Size;
            self.send(SceneMsg::Lens(lens));
        }
        let set = atlas_scene::HighlightSet::files(
            self.source
                .city
                .buildings
                .iter()
                .enumerate()
                .filter(|(i, b)| b.module % 7 == 0 || i % 50 == 0)
                .map(|(i, _)| i as u32)
                .collect(),
        );
        let mask = set.mask(&self.source.city);
        let counts = atlas_scene::HighlightCounts::new(&self.source.city, &mask);
        println!(
            "highlight: {} files lit in {} districts",
            counts.lit,
            counts.lit_districts()
        );
        self.send(SceneMsg::Highlight(Some(set)));
        self.map.set_highlight_counts(Some(Arc::new(counts)));
    }

    /// The lens `id` over the city's own heights: Size colours by height,
    /// Structure by unit.
    fn lens(&self, id: LensId) -> LensInput {
        let height: Arc<[f32]> = self
            .source
            .city
            .buildings
            .iter()
            .map(|b| b.height)
            .collect();
        let colour = match id {
            LensId::Size => LensColour::Height,
            LensId::Structure => {
                LensColour::Category(self.source.files.iter().map(|f| f.unit).collect())
            }
        };
        LensInput { id, height, colour }
    }

    /// Hands the worker a message and applies what it sends back.
    fn send(&mut self, msg: SceneMsg) {
        let now = self.clock.now_ms();
        for batch in self.worker.handle(msg, now as u64) {
            if let Err(e) = self.map.apply(&batch, now) {
                eprintln!("viewer: scene batch refused: {e}");
            }
        }
    }

    /// A switch that waited for a blend to end is due.
    fn tick_worker(&mut self) {
        let now = self.clock.now_ms();
        if self.worker.next_deadline().is_some_and(|d| d as f64 <= now) {
            self.send(SceneMsg::Tick);
            self.dirty = true;
        }
    }

    fn render(&mut self) {
        self.tick_worker();
        self.take_picks();
        let now = self.clock.now_ms();
        if !self.map.needs_frame(now, self.dirty) {
            // Idle time does not count towards the governor.
            self.break_run();
            // A lens switch waiting for the blend to end: come back for it
            // (see `about_to_wait`).
            if let Some(d) = self.worker.next_deadline() {
                self.wake_at = Some(d as f64);
            }
            return;
        }
        // A fixed cap on a faster display: skip this refresh and come back
        // when the next frame is due (see `about_to_wait`).
        if !self.pacer.ready(now) {
            self.wake_at = Some(self.pacer.next_wake());
            return;
        }
        self.wake_at = None;
        self.mode
            .update(&mut self.camera, self.map.animations(), now);
        self.sync_ribbons();
        let select_ms = self.map.prepare_at(&self.camera, now);
        self.window.pre_present_notify();
        let map_stats = self.map.draw(&self.camera, now);
        let own_ms = self.clock.now_ms() - now;
        let stats = map_stats.render;
        match stats.skipped {
            None => {
                let changed = self.last_stats.is_none_or(|s| {
                    (s.instances, s.draw_calls) != (stats.instances, stats.draw_calls)
                }) || self.last_zoom != self.map.zoom_level();
                self.last_zoom = self.map.zoom_level();
                if changed || self.last_title.elapsed() >= TITLE_EVERY {
                    self.last_title = Instant::now();
                    self.window.set_title(&format!(
                        "Atlas viewer: {}, {} instances, {} draw calls, {} plates, {} fading, \
                         select {:.2} ms, {} labels {:.2} ms, {} ribbons, quality {} {}{}{}",
                        self.last_zoom.map_or("no scene", ZoomLevel::name),
                        stats.instances,
                        stats.draw_calls,
                        stats.plate_instances,
                        map_stats.selection.fades,
                        select_ms,
                        self.map.labels().len(),
                        self.map.label_stats().elapsed_us as f64 / 1000.0,
                        stats.ribbons,
                        self.map.renderer().quality_level().name(),
                        self.map.renderer().governor().ribbon_detail().name(),
                        if map_stats.selection.capped {
                            ", capped"
                        } else {
                            ""
                        },
                        self.selected
                            .map_or(String::new(), |p| format!(", selected {p:?}"))
                    ));
                }
                self.last_stats = Some(stats);
                // Only frames really drawn count against the cap.
                self.pacer.mark_drawn(now);
                self.dirty = false;
                self.govern(now, own_ms);
            }
            // Draw again once the surface is usable. Occluded, zero size,
            // timeout, validation and a lost surface wait for the next
            // window event (Occluded(false), Resized, input) instead of
            // spinning.
            Some(FrameSkip::Reconfigured | FrameSkip::Recreated) => {
                self.break_run();
                self.window.request_redraw();
            }
            Some(_) => self.break_run(),
        }
        // Keep an animation running only while frames are really drawn, so a
        // hidden window does not redraw in a loop.
        let more = self.map.animations().active(now) || self.worker.next_deadline().is_some();
        self.continuous = stats.skipped.is_none() && more;
        if self.continuous {
            self.window.request_redraw();
        }
    }
}

impl State {
    /// The run of frames broke (idle turn, skipped frame): the gap to the
    /// next frame is not a frame time.
    fn break_run(&mut self) {
        self.map.renderer_mut().note_idle();
        self.last_frame_ms = None;
        self.continuous = false;
    }

    /// Applies the low-power decision and says what changed.
    fn sync_low_power(&mut self) {
        let now = self.clock.now_ms();
        let event = self.low_power.sync(
            &mut LowPowerParts {
                map: &mut self.map,
                camera: &mut self.camera,
                mode: &mut self.mode,
                pacer: &mut self.pacer,
            },
            now,
        );
        if let Some(event) = event {
            match event.0 {
                Some(reason) => println!("low power: on ({}): {}", reason.name(), reason.message()),
                None => println!("low power: off"),
            }
            self.dirty = true;
            self.window.request_redraw();
        }
    }

    /// Feeds the quality governor one frame drawn at `now`: the interval
    /// since the previous frame when that one asked for this one at once
    /// (an animation), else this frame's own time, `own_ms` (select, draw
    /// and present), since input paced it. A cap below the governor's 45
    /// frames per second sets the interval itself, so the governor is not
    /// fed then.
    fn govern(&mut self, now: f64, own_ms: f64) {
        let capped_low = self
            .pacer
            .cap()
            .interval_ms()
            .is_some_and(|i| i > 1000.0 / atlas_render::governor::STEP_DOWN_BELOW_FPS);
        let previous = self.last_frame_ms.replace(now);
        let r = self.map.renderer_mut();
        if capped_low {
            r.note_idle();
            return;
        }
        let frame_ms = match previous {
            Some(previous) if self.continuous => now - previous,
            _ => own_ms,
        };
        match r.note_frame(now, frame_ms) {
            Some(GovernorEvent::StepDown(l) | GovernorEvent::StepUp(l)) => {
                println!("governor: quality {} ({:?})", l.name(), r.quality());
                self.dirty = true;
                self.window.request_redraw();
            }
            Some(GovernorEvent::Ribbons(d)) => {
                println!("governor: {}", d.name());
                self.dirty = true;
                self.window.request_redraw();
            }
            Some(GovernorEvent::ProposeLowPower) => {
                println!("governor: below 30 frames per second at the bottom rung");
                self.low_power.on_governor(GovernorEvent::ProposeLowPower);
                self.sync_low_power();
            }
            None => {}
        }
    }
}

struct App {
    options: RendererOptions,
    buildings: u32,
    seed: u64,
    frame_cap: FrameCap,
    reduced_motion: bool,
    state: Option<State>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Atlas viewer")
                        .with_inner_size(LogicalSize::new(1280.0, 800.0)),
                )
                .expect("create window"),
        );
        // Physical pixels, never logical (decision 0002).
        let size = window.inner_size();
        let renderer = Renderer::new_blocking(
            RenderTarget::Window(window.clone()),
            PhysicalSize::new(size.width, size.height),
            self.options,
        )
        .expect("start renderer");
        let info = renderer.adapter_info();
        println!(
            "adapter: {} ({:?}, {:?}), present mode: {:?}, surface {}x{} physical px, \
             quality {:?} of {:?} (M cycles)",
            info.name,
            info.backend,
            info.device_type,
            renderer.present_mode(),
            size.width,
            size.height,
            renderer.quality(),
            renderer.caps()
        );

        let mut built = synthetic_scene(self.buildings, self.seed);
        // Stand-in symbols, so facade floors show at Symbols level (#107).
        let floors = synthetic_floors(&mut built, self.seed);
        let clock = MonotonicClock::new();
        let t = std::time::Instant::now();
        let mut map = MapRenderer::new(renderer);
        map.animations_mut().set_reduced_motion(self.reduced_motion);
        for batch in built.batches.iter().chain(&floors) {
            map.apply(batch, clock.now_ms())
                .expect("worker batches apply");
        }
        println!(
            "{} buildings (seed {:#x}): generate {:.0} ms, scene build {:.0} ms, \
             scene data {:.0} MB, instances {:.0} MB, apply and upload {:.0} ms",
            self.buildings,
            self.seed,
            built.generate_ms,
            built.build_ms,
            map.snapshot().map_or(0, |s| s.data.heap_bytes()) as f64 / 1e6,
            map.instance_bytes() as f64 / 1e6,
            t.elapsed().as_secs_f64() * 1e3,
        );
        // Labels for the zoom level in force, with made-up names (#111).
        map.set_label_source(Some(Box::new(atlas_scene::SyntheticLabels)));
        map.set_label_display_scale(window.scale_factor() as f32);
        let (w, h) = (f64::from(built.extent.0), f64::from(built.extent.1));
        let mut camera = MapCamera::default();
        camera.set_viewport(size.width, size.height);

        let bounds = (DVec2::new(0.0, -h), DVec2::new(w, 0.0));
        let limits = ZoomLimits::for_city(&camera, bounds.0, bounds.1);
        let low_power = LowPower::new(
            LowPowerSetting::from_env(),
            atlas_render::detect_low_power(map.renderer().adapter_info()),
        );
        let mut state = State {
            window,
            map,
            worker: built.worker,
            source: built.source,
            next_lens: LensId::Size,
            shown_lens: None,
            camera,
            mode: ModeSwitch::new(),
            bounds,
            limits,
            cursor: DVec2::ZERO,
            left_down: false,
            right_down: false,
            press_at: None,
            selected: None,
            hovered: None,
            next_pick: 0,
            hover_cutoff: 0,
            modifiers: ModifiersState::empty(),
            last_stats: None,
            last_zoom: None,
            last_title: Instant::now(),
            clock,
            pacer: FramePacer::new(self.frame_cap),
            low_power,
            dirty: true,
            wake_at: None,
            last_frame_ms: None,
            continuous: false,
            ribbon_mode: 0,
            ribbon_sets: None,
            ribbon_grain: None,
        };
        state.fit();
        state.sync_low_power();
        state.redraw();
        self.state = Some(state);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let moved = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                false
            }
            WindowEvent::Resized(size) => {
                state
                    .map
                    .renderer_mut()
                    .resize(PhysicalSize::new(size.width, size.height));
                state.camera.set_viewport(size.width, size.height);
                state.limits = ZoomLimits::for_city(&state.camera, state.bounds.0, state.bounds.1);
                state.limits.apply(&mut state.camera);
                true
            }
            WindowEvent::Occluded(false) => true,
            WindowEvent::RedrawRequested => {
                // The system may ask too (expose, restore): the window needs
                // its picture, so this always counts as a change.
                state.dirty = true;
                state.render();
                false
            }
            WindowEvent::ModifiersChanged(m) => {
                state.modifiers = m.state();
                false
            }
            WindowEvent::CursorLeft { .. } => {
                // Nothing is hovered once the cursor left the map.
                state.next_pick += 1;
                state.hover_cutoff = state.next_pick * 2;
                state.hovered = None;
                state.map.set_hover(None);
                true
            }
            WindowEvent::CursorMoved { position, .. } => {
                let now = DVec2::new(position.x, position.y);
                let prev = std::mem::replace(&mut state.cursor, now);
                let d = now - prev;
                if state.left_down {
                    state.camera.pan_screen(prev, now);
                    true
                } else if state.right_down {
                    if state.modifiers.shift_key() {
                        state.camera.set_tilt(state.camera.tilt - d.y * 0.005);
                    } else {
                        state.camera.rotate(d.x * 0.005);
                    }
                    true
                } else {
                    state.pick(PickMode::Hover);
                    false
                }
            }
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => {
                let down = button_state == ElementState::Pressed;
                match button {
                    MouseButton::Left => {
                        state.left_down = down;
                        if down {
                            state.press_at = Some(state.cursor);
                        } else if state
                            .press_at
                            .take()
                            .is_some_and(|p| p.distance(state.cursor) < 3.0)
                        {
                            state.pick(PickMode::Click);
                        }
                    }
                    MouseButton::Right => state.right_down = down,
                    MouseButton::Middle if down => state.fit(),
                    _ => {}
                }
                button == MouseButton::Middle && down
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                state
                    .limits
                    .zoom_about(&mut state.camera, state.cursor, 0.85f64.powf(lines));
                true
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                state.on_key(&event.logical_key, event_loop)
            }
            _ => false,
        };
        if moved {
            state.redraw();
        }
    }

    /// Sleeps until the frame the cap held back is due, then asks for it;
    /// otherwise waits for the next event.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        state.take_picks();
        let now = state.clock.now_ms();
        // A pick waiting for a frame of a new scene version asks for it.
        if state.wake_at.is_none() && state.map.needs_frame(now, false) {
            state.window.request_redraw();
        }
        // A pick in flight needs polls, not frames: come back shortly.
        let poll_at = state
            .map
            .picks_pending()
            .then(|| Instant::now() + Duration::from_millis(2));
        // The frame the cap held back.
        let frame_at = state.wake_at.and_then(|at| {
            let left_ms = at - now;
            if left_ms <= 0.0 {
                state.wake_at = None;
                state.window.request_redraw();
                None
            } else {
                Some(Instant::now() + Duration::from_secs_f64(left_ms / 1e3))
            }
        });
        let flow = match (poll_at, frame_at) {
            (Some(a), Some(b)) => ControlFlow::WaitUntil(a.min(b)),
            (Some(a), None) | (None, Some(a)) => ControlFlow::WaitUntil(a),
            (None, None) => ControlFlow::Wait,
        };
        event_loop.set_control_flow(flow);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ViewerArgs {
        buildings,
        seed,
        no_vsync,
        frame_cap,
        reduced_motion,
    } = parse_args(&args).unwrap_or_else(|e| {
        eprintln!("error: {e}\n{USAGE}");
        std::process::exit(2);
    });
    let options = RendererOptions {
        present_mode: if no_vsync {
            PresentModePref::NoVsync
        } else {
            PresentModePref::Vsync
        },
        ..RendererOptions::default()
    };
    let event_loop = EventLoop::new().expect("event loop");
    // Default control flow is `Wait`: the loop sleeps until an event arrives,
    // so an idle map costs nothing (SDD 18.5).
    let mut app = App {
        options,
        buildings,
        seed,
        frame_cap,
        reduced_motion,
        state: None,
    };
    event_loop.run_app(&mut app).expect("run viewer");
}
