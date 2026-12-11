//! A small viewer over a hard-coded demo city of 10,000 boxes.
//!
//! ```text
//! cargo run -p atlas-render --example viewer --release [-- --no-vsync]
//! ```
//!
//! Controls (SDD 17.2): drag to move, wheel to zoom about the cursor,
//! right-drag to rotate, Shift + right-drag to tilt, W A S D or arrows to
//! move, Q and E to rotate, R and F to tilt, + and - to zoom, Home or middle
//! click to fit everything, L to blend between the two lens sets, Esc to quit.
//!
//! The title bar shows instances and draw calls of the last frame. Nothing is
//! redrawn while nothing moves.

use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_render::{
    BuildingBatch, BuildingInstance, FrameSkip, FrameStats, MapCamera, PhysicalSize,
    PresentModePref, RenderTarget, Renderer, RendererOptions, pack_rgba,
};
use glam::{DVec2, DVec3};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

/// Districts per side; each district is one batch with its own origin.
const DISTRICTS: u32 = 4;
/// Plots per district side. 4 * 4 * 25 * 25 = 10,000 buildings.
const PLOTS: u32 = 25;
/// Plot pitch in cells (largest plot is 8 cells, SDD 4.3).
const PITCH: f64 = 9.0;
/// Street between districts, in cells.
const DISTRICT_GAP: f64 = 12.0;
/// Lens transitions last 400 ms (SDD 4.4).
const LENS_TWEEN: Duration = Duration::from_millis(400);

/// Okabe-Ito district colours (SDD 4.4).
const DISTRICT_COLOURS: [(u8, u8, u8); 8] = [
    (0xE6, 0x9F, 0x00),
    (0x56, 0xB4, 0xE9),
    (0x00, 0x9E, 0x73),
    (0xF0, 0xE4, 0x42),
    (0x00, 0x72, 0xB2),
    (0xD5, 0x5E, 0x00),
    (0xCC, 0x79, 0xA7),
    (0x9A, 0xA3, 0xB2),
];

/// A small integer hash so the city is the same on every run.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

struct City {
    instances: Vec<BuildingInstance>,
    /// (origin, instance range) per district.
    districts: Vec<(DVec3, std::ops::Range<u32>)>,
    min: DVec2,
    max: DVec2,
}

fn demo_city() -> City {
    let district_side = f64::from(PLOTS) * PITCH;
    let mut instances = Vec::with_capacity((DISTRICTS * DISTRICTS * PLOTS * PLOTS) as usize);
    let mut districts = Vec::new();
    for dy in 0..DISTRICTS {
        for dx in 0..DISTRICTS {
            let d = dy * DISTRICTS + dx;
            let origin = DVec3::new(
                f64::from(dx) * (district_side + DISTRICT_GAP),
                f64::from(dy) * (district_side + DISTRICT_GAP),
                0.0,
            );
            let (r, g, b) = DISTRICT_COLOURS[d as usize % DISTRICT_COLOURS.len()];
            let start = instances.len() as u32;
            for py in 0..PLOTS {
                for px in 0..PLOTS {
                    let h = hash(d * 100_003 + py * PLOTS + px);
                    let footprint = 1 + h % 8;
                    let height_a = 1.0 + (hash(h) % 40) as f32;
                    // Set b: a "heat" lens, height and colour from another hash.
                    let heat = hash(h ^ 0x9e37_79b9) % 256;
                    let height_b = 1.0 + heat as f32 / 8.0;
                    let color_b = pack_rgba(255, (255 - heat) as u8, 64, 255);
                    instances.push(BuildingInstance {
                        local_xy: [
                            (f64::from(px) * PITCH) as f32,
                            (f64::from(py) * PITCH) as f32,
                        ],
                        footprint: footprint as f32,
                        height_a,
                        height_b,
                        color_a: pack_rgba(r, g, b, 255),
                        color_b,
                        flags: 0,
                    });
                }
            }
            districts.push((origin, start..instances.len() as u32));
        }
    }
    let total = f64::from(DISTRICTS) * (district_side + DISTRICT_GAP) - DISTRICT_GAP;
    City {
        instances,
        districts,
        min: DVec2::ZERO,
        max: DVec2::splat(total),
    }
}

struct LensTween {
    start: Instant,
    from: f32,
    to: f32,
}

struct State {
    window: Arc<Window>,
    renderer: Renderer,
    camera: MapCamera,
    batches: Vec<BuildingBatch>,
    bounds: (DVec2, DVec2),
    cursor: DVec2,
    left_down: bool,
    right_down: bool,
    modifiers: ModifiersState,
    lens_to: f32,
    lens_tween: Option<LensTween>,
    last_stats: Option<FrameStats>,
}

impl State {
    fn fit(&mut self) {
        let (min, max) = self.bounds;
        self.camera.fit(min, max);
    }

    fn redraw(&self) {
        self.window.request_redraw();
    }

    fn on_key(&mut self, key: &Key, event_loop: &ActiveEventLoop) -> bool {
        let step = self.camera.distance * 0.05;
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
                "+" | "=" => self.camera.zoom_about(self.camera.viewport * 0.5, 0.8),
                "-" | "_" => self.camera.zoom_about(self.camera.viewport * 0.5, 1.25),
                "l" | "L" => {
                    self.lens_to = 1.0 - self.lens_to;
                    self.lens_tween = Some(LensTween {
                        start: Instant::now(),
                        from: self.renderer.lens_blend(),
                        to: self.lens_to,
                    });
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn render(&mut self) {
        if let Some(t) = &self.lens_tween {
            let k = (t.start.elapsed().as_secs_f32() / LENS_TWEEN.as_secs_f32()).min(1.0);
            self.renderer.set_lens_blend(t.from + (t.to - t.from) * k);
            if k >= 1.0 {
                self.lens_tween = None;
            }
        }
        self.window.pre_present_notify();
        let stats = self.renderer.render(&self.camera, &self.batches);
        match stats.skipped {
            None => {
                let changed = self.last_stats.is_none_or(|s| {
                    (s.instances, s.draw_calls) != (stats.instances, stats.draw_calls)
                });
                if changed {
                    self.window.set_title(&format!(
                        "Atlas viewer: {} instances, {} draw calls",
                        stats.instances, stats.draw_calls
                    ));
                }
                self.last_stats = Some(stats);
            }
            // Draw again once the surface is usable. Occluded, zero size,
            // timeout, validation and a lost surface wait for the next
            // window event (Occluded(false), Resized, input) instead of
            // spinning.
            Some(FrameSkip::Reconfigured | FrameSkip::Recreated) => self.redraw(),
            Some(_) => {}
        }
        // Keep a lens tween running only while frames are really drawn, so a
        // hidden window does not redraw in a loop.
        if self.lens_tween.is_some() && stats.skipped.is_none() {
            self.redraw();
        }
    }
}

struct App {
    options: RendererOptions,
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
        let mut renderer = Renderer::new_blocking(
            RenderTarget::Window(window.clone()),
            PhysicalSize::new(size.width, size.height),
            self.options,
        )
        .expect("start renderer");
        let info = renderer.adapter_info();
        println!(
            "adapter: {} ({:?}, {:?}), present mode: {:?}, surface {}x{} physical px",
            info.name,
            info.backend,
            info.device_type,
            renderer.present_mode(),
            size.width,
            size.height
        );

        let city = demo_city();
        let buffer = renderer.upload_instances(&city.instances);
        let batches = city
            .districts
            .iter()
            .map(|(origin, range)| BuildingBatch {
                buffer,
                origin: *origin,
                instances: range.clone(),
            })
            .collect();
        let mut camera = MapCamera::default();
        camera.set_viewport(size.width, size.height);

        let mut state = State {
            window,
            renderer,
            camera,
            batches,
            bounds: (city.min, city.max),
            cursor: DVec2::ZERO,
            left_down: false,
            right_down: false,
            modifiers: ModifiersState::empty(),
            lens_to: 0.0,
            lens_tween: None,
            last_stats: None,
        };
        state.fit();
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
                    .renderer
                    .resize(PhysicalSize::new(size.width, size.height));
                state.camera.set_viewport(size.width, size.height);
                true
            }
            WindowEvent::Occluded(false) => true,
            WindowEvent::RedrawRequested => {
                state.render();
                false
            }
            WindowEvent::ModifiersChanged(m) => {
                state.modifiers = m.state();
                false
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
                    MouseButton::Left => state.left_down = down,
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
                state.camera.zoom_about(state.cursor, 0.85f64.powf(lines));
                true
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                state.on_key(&event.logical_key, event_loop) || state.lens_tween.is_some()
            }
            _ => false,
        };
        if moved {
            state.redraw();
        }
    }
}

fn main() {
    let no_vsync = std::env::args().any(|a| a == "--no-vsync");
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
        state: None,
    };
    event_loop.run_app(&mut app).expect("run viewer");
}
