//! Research prototype for issue #120: the native map and the web layer in one
//! window on Linux, on X11 and on Wayland. Not product code; the shell
//! (`src/shell.rs`) is untouched. Findings: `docs/research/linux-layering.md`.
//!
//! Route 3 of the report: wgpu renders the demo city offscreen, each frame is
//! read back and painted by a `gtk::DrawingArea`, and the WebKitGTK webview
//! (transparent background) sits above it in a `gtk::Overlay`. GTK composes
//! both in one surface, so there is no stacking between a swap chain and the
//! webview and no compositor or window transparency is needed. It uses tao
//! and wry directly (the versions Tauri 2.13 uses, through
//! `tauri_runtime_wry`), not a Tauri app: the report says what Tauri needs.
//!
//! ```text
//! cargo run -p atlas-app --example linux_layering -- [--secs N] [--resize-at N] [--capture-at N] [--out DIR] [--no-webview] [--docked]
//! ```
//!
//! - `--secs N`: quit after N seconds (default 20).
//! - `--resize-at N`: resize the window to 1000 x 700 after N seconds
//!   (default 8).
//! - `--capture-at N`: after N seconds (default 5), draw the window's widget
//!   tree into an image in-process and write `self-capture.png` to `--out`
//!   (default the current folder), then print three pixels a self-test
//!   would classify. No X11 or Wayland call is involved.
//! - `--no-webview`: the map alone, for comparison.
//! - `--docked`: docked layout instead: two opaque webviews (rail and
//!   inspector) at the window edges in a `gtk::Fixed`, the map between them
//!   taking native presses.
//!
//! Lines starting `linux_layering:` report the display server, the adapter,
//! the per-frame read-back and copy times (software renderer in the
//! container: not a measurement), pointer events that reached the page, and
//! the self-capture reading. Builds to an empty program outside Linux.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("linux_layering: this prototype runs on Linux only");
}

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use atlas_app::{demo_scene, orbit_camera};
    use atlas_render::{
        BuildingBatch, PhysicalSize, RenderTarget, Renderer, RendererOptions, Shape,
    };
    use glam::DVec2;
    use gtk::cairo;
    use gtk::glib;
    use gtk::prelude::*;
    use tauri_runtime_wry::tao::dpi::LogicalSize;
    use tauri_runtime_wry::tao::event::{Event, WindowEvent};
    use tauri_runtime_wry::tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tauri_runtime_wry::tao::platform::unix::{EventLoopWindowTargetExtUnix, WindowExtUnix};
    use tauri_runtime_wry::tao::window::WindowBuilder;
    use tauri_runtime_wry::wry::{WebViewBuilder, WebViewBuilderExtUnix};

    /// The orbit runs this many times faster than the shell's, so two
    /// screenshots a second apart show a different picture.
    const TIME_SCALE: f64 = 20.0;

    /// One translucent panel, one opaque panel, and a full-window input
    /// layer that reports pointer presses to Rust, as the shell's page does.
    const PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><style>
html, body { margin: 0; height: 100%; background: transparent; font: 15px sans-serif; }
#input { position: fixed; inset: 0; }
.panel { position: fixed; top: 24px; bottom: 24px; width: 260px; padding: 16px;
         box-sizing: border-box; border-radius: 10px; color: #fff; }
#translucent { left: 34%; right: 34%; width: auto; top: 34%; bottom: 34%; background: rgba(20, 30, 60, 0.55); }
#opaque { right: 24px; background: rgb(250, 250, 250); color: #111; }
#patch { position: absolute; left: 16px; bottom: 16px; width: 64px; height: 64px; background: #ff00ff; }
</style></head><body>
<div id="input"></div>
<div class="panel" id="translucent"><b>Translucent panel</b><p>rgba alpha 0.55: the map shows through.</p><p id="count">pointer events: 0</p></div>
<div class="panel" id="opaque" onpointerdown="window.ipc.postMessage('opaque panel pointerdown')"><b>Opaque panel</b><p>The map must not show through here.</p><div id="patch"></div></div>
<script>
let n = 0;
document.getElementById('input').addEventListener('pointerdown', (e) => {
  n += 1;
  document.getElementById('count').textContent = 'pointer events: ' + n;
  window.ipc.postMessage('pointerdown ' + Math.round(e.clientX) + ' ' + Math.round(e.clientY));
});
</script></body></html>"#;

    /// Docked layout widths in logical pixels, as the shell's
    /// `layout::docked_rects` uses.
    const RAIL_W: f64 = 72.0;
    const INSPECTOR_W: f64 = 420.0;

    const RAIL_PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><style>
html, body { margin: 0; height: 100%; background: rgb(43, 47, 58); color: #fff; font: 13px sans-serif; }
</style></head><body onpointerdown="window.ipc.postMessage('rail pointerdown')"><p style="padding: 8px">Rail</p></body></html>"#;

    const INSPECTOR_PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><style>
html, body { margin: 0; height: 100%; background: rgb(250, 250, 250); color: #111; font: 15px sans-serif; }
#patch { position: absolute; left: 16px; bottom: 16px; width: 64px; height: 64px; background: #ff00ff; }
</style></head><body onpointerdown="window.ipc.postMessage('inspector pointerdown')"><p style="padding: 16px"><b>Inspector</b> (opaque, docked)</p><div id="patch"></div></body></html>"#;

    fn rect(x: f64, width: f64, height: f64) -> tauri_runtime_wry::wry::Rect {
        use tauri_runtime_wry::wry::dpi::{LogicalPosition, LogicalSize as WryLogicalSize};
        tauri_runtime_wry::wry::Rect {
            position: LogicalPosition::new(x, 0.0).into(),
            size: WryLogicalSize::new(width, height).into(),
        }
    }

    struct Args {
        secs: u64,
        resize_at: u64,
        capture_at: u64,
        out: PathBuf,
        no_webview: bool,
        docked: bool,
    }

    fn parse_args() -> Args {
        let mut args = Args {
            secs: 20,
            resize_at: 8,
            capture_at: 5,
            out: PathBuf::from("."),
            no_webview: false,
            docked: false,
        };
        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            if flag == "--no-webview" {
                args.no_webview = true;
                continue;
            }
            if flag == "--docked" {
                args.docked = true;
                continue;
            }
            let value = it.next().unwrap_or_else(|| usage(&flag));
            match flag.as_str() {
                "--secs" => args.secs = value.parse().unwrap_or_else(|_| usage(&flag)),
                "--resize-at" => args.resize_at = value.parse().unwrap_or_else(|_| usage(&flag)),
                "--capture-at" => args.capture_at = value.parse().unwrap_or_else(|_| usage(&flag)),
                "--out" => args.out = PathBuf::from(value),
                _ => usage(&flag),
            }
        }
        args
    }

    fn usage(flag: &str) -> ! {
        eprintln!(
            "linux_layering: bad argument {flag}\nusage: linux_layering [--secs N] [--resize-at N] [--capture-at N] [--out DIR] [--no-webview] [--docked]"
        );
        std::process::exit(2);
    }

    /// The map: an offscreen renderer and the last frame as a cairo image.
    struct Map {
        renderer: Renderer,
        batches: Vec<BuildingBatch>,
        min: DVec2,
        max: DVec2,
        image: Option<cairo::ImageSurface>,
        start: Instant,
        frames: u64,
        render_ms: f64,
        readback_ms: f64,
        copy_ms: f64,
    }

    impl Map {
        fn new() -> Self {
            let scene = demo_scene();
            let mut renderer = Renderer::new_blocking(
                RenderTarget::Offscreen,
                PhysicalSize::new(1280, 800),
                RendererOptions::default(),
            )
            .unwrap_or_else(|e| {
                eprintln!("linux_layering: the renderer did not start: {e:?}");
                std::process::exit(1);
            });
            let info = renderer.adapter_info();
            println!(
                "linux_layering: adapter=\"{}\" backend={:?} device_type={:?}",
                info.name, info.backend, info.device_type
            );
            let buffer = renderer.upload_instances(&scene.instances);
            let batches = scene
                .batches
                .iter()
                .map(|(origin, range)| BuildingBatch {
                    buffer,
                    origin: *origin,
                    instances: range.clone(),
                    shape: Shape::Tower,
                })
                .collect();
            Self {
                renderer,
                batches,
                min: scene.min,
                max: scene.max,
                image: None,
                start: Instant::now(),
                frames: 0,
                render_ms: 0.0,
                readback_ms: 0.0,
                copy_ms: 0.0,
            }
        }

        /// Renders one frame at `width` by `height` physical pixels and
        /// converts it into a cairo image.
        fn frame(&mut self, width: u32, height: u32) {
            if width == 0 || height == 0 {
                return;
            }
            // Past the adapter's largest texture the read-back would fail on
            // every frame; draw the largest frame that fits (it is then
            // painted unscaled, cropped at the edges).
            let max = self.renderer.max_texture_dimension();
            let (width, height) = (width.min(max), height.min(max));
            if self.renderer.size() != PhysicalSize::new(width, height) {
                self.renderer.resize(PhysicalSize::new(width, height));
            }
            let t = self.start.elapsed().as_secs_f64() * TIME_SCALE;
            let camera = orbit_camera(t, self.min, self.max, width, height);
            let t0 = Instant::now();
            self.renderer.render(&camera, &self.batches);
            let t1 = Instant::now();
            let rgba = match self.renderer.read_pixels() {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("linux_layering: read-back failed: {e:?}");
                    return;
                }
            };
            let t2 = Instant::now();
            self.image = to_cairo(&rgba, width, height);
            let t3 = Instant::now();
            self.frames += 1;
            self.render_ms += ms(t1 - t0);
            self.readback_ms += ms(t2 - t1);
            self.copy_ms += ms(t3 - t2);
        }

        fn report(&mut self) {
            if self.frames == 0 {
                return;
            }
            let n = self.frames as f64;
            let size = self.renderer.size();
            println!(
                "linux_layering: frames={} size={}x{} avg render_ms={:.2} readback_ms={:.2} copy_ms={:.2} (software renderer, not a measurement)",
                self.frames,
                size.width,
                size.height,
                self.render_ms / n,
                self.readback_ms / n,
                self.copy_ms / n
            );
            self.frames = 0;
            self.render_ms = 0.0;
            self.readback_ms = 0.0;
            self.copy_ms = 0.0;
        }
    }

    fn ms(d: Duration) -> f64 {
        d.as_secs_f64() * 1000.0
    }

    /// RGBA rows, top first, into cairo's premultiplied native-endian ARGB32
    /// (B, G, R, A in memory on little-endian). The map is opaque, so
    /// premultiplication changes nothing.
    fn to_cairo(rgba: &[u8], width: u32, height: u32) -> Option<cairo::ImageSurface> {
        let w = i32::try_from(width).ok()?;
        let h = i32::try_from(height).ok()?;
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
        let stride = usize::try_from(surface.stride()).ok()?;
        {
            let mut data = surface.data().ok()?;
            let row = width as usize * 4;
            for y in 0..height as usize {
                let src = &rgba[y * row..(y + 1) * row];
                let dst = &mut data[y * stride..y * stride + row];
                for (d, s) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0)
                {
                    let px = u32::from_be_bytes([s[3], s[0], s[1], s[2]]);
                    d.copy_from_slice(&px.to_ne_bytes());
                }
            }
        }
        surface.mark_dirty();
        Some(surface)
    }

    /// Draws `widget` and its children into an image, the way a self-test
    /// would read the composed window without any display-server call, and
    /// writes it as a PNG. Returns the image for classification.
    /// The image is in physical pixels (allocation times GTK's scale), with
    /// the scale as its device scale, so the map is drawn as on screen.
    fn self_capture(widget: &gtk::Overlay, out: &Path) -> Option<(cairo::ImageSurface, i32)> {
        let a = widget.allocation();
        let scale = widget.scale_factor().max(1);
        let (pw, ph) = (a.width() * scale, a.height() * scale);
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, pw, ph).ok()?;
        surface.set_device_scale(f64::from(scale), f64::from(scale));
        {
            let cr = cairo::Context::new(&surface).ok()?;
            widget.draw(&cr);
        }
        surface.flush();
        let path = out.join("self-capture.png");
        let saved = gtk::gdk::pixbuf_get_from_surface(&surface, 0, 0, pw, ph)
            .map(|p| p.savev(&path, "png", &[]));
        match saved {
            Some(Ok(())) => println!("linux_layering: self-capture written to {}", path.display()),
            Some(Err(e)) => eprintln!("linux_layering: could not write {}: {e}", path.display()),
            None => eprintln!("linux_layering: could not convert the self-capture"),
        }
        Some((surface, scale))
    }

    /// The colour at logical point (x, y) of a self-capture made at
    /// `scale`, as RGB.
    fn pixel(surface: &mut cairo::ImageSurface, scale: i32, x: i32, y: i32) -> Option<[u8; 3]> {
        let (x, y) = (x * scale, y * scale);
        let stride = usize::try_from(surface.stride()).ok()?;
        let (w, h) = (surface.width(), surface.height());
        if x < 0 || y < 0 || x >= w || y >= h {
            return None;
        }
        let data = surface.data().ok()?;
        let i = y as usize * stride + x as usize * 4;
        let px = u32::from_ne_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        let [_, r, g, b] = px.to_be_bytes();
        Some([r, g, b])
    }

    pub fn main() {
        let args = parse_args();
        if args.docked && args.no_webview {
            usage("--no-webview with --docked");
        }
        let event_loop = EventLoopBuilder::<()>::new().build();
        let display = if event_loop.is_wayland() {
            "wayland"
        } else if event_loop.is_x11() {
            "x11"
        } else {
            "unknown"
        };
        println!(
            "linux_layering: display_server={display} route=gtk-overlay-copy layout={}",
            if args.docked { "docked" } else { "overlay" }
        );

        let window = WindowBuilder::new()
            .with_title("Atlas Linux layering prototype (#120)")
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .build(&event_loop)
            .unwrap_or_else(|e| {
                eprintln!("linux_layering: no window: {e}");
                std::process::exit(1);
            });

        // The widget tree: Overlay { DrawingArea (map), overlay: web layer }.
        // Overlay layout: the web layer is a Box with one full-window
        // transparent webview. Docked layout: it is a Fixed (the container
        // Tauri's multiwebview mode uses) with two opaque webviews at the
        // sides, and it lets input through where it has no child.
        let overlay = gtk::Overlay::new();
        let area = gtk::DrawingArea::new();
        overlay.add(&area);
        let web_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let fixed = gtk::Fixed::new();
        if args.docked {
            overlay.add_overlay(&fixed);
            overlay.set_overlay_pass_through(&fixed, true);
        } else {
            overlay.add_overlay(&web_box);
        }
        if let Some(vbox) = window.default_vbox() {
            vbox.pack_start(&overlay, true, true, 0);
        }
        overlay.show_all();

        let ipc = |req: tauri_runtime_wry::wry::http::Request<String>| {
            println!("linux_layering: page received {}", req.body());
        };
        let fail = |e: tauri_runtime_wry::wry::Error| -> ! {
            eprintln!("linux_layering: no webview: {e}");
            std::process::exit(1);
        };
        let mut webviews = Vec::new();
        if args.docked {
            for (page, x, w) in [
                (RAIL_PAGE, 0.0, RAIL_W),
                (INSPECTOR_PAGE, 1280.0 - INSPECTOR_W, INSPECTOR_W),
            ] {
                let webview = WebViewBuilder::new()
                    .with_html(page)
                    .with_ipc_handler(ipc)
                    .with_bounds(rect(x, w, 800.0))
                    .build_gtk(&fixed)
                    .unwrap_or_else(|e| fail(e));
                webviews.push(webview);
            }
        } else if !args.no_webview {
            let webview = WebViewBuilder::new()
                .with_transparent(true)
                .with_html(PAGE)
                .with_ipc_handler(ipc)
                .build_gtk(&web_box)
                .unwrap_or_else(|e| fail(e));
            webviews.push(webview);
        }
        let webviews = Rc::new(webviews);

        // Docked: keep the panels at the window edges. Moving a child of
        // the Fixed inside `size-allocate` queues a resize in the middle of
        // an allocation, which GTK ignores; do it from an idle callback, once
        // per size, at default priority: GTK's own idle priority would wait
        // behind the frame work on the main thread.
        if args.docked {
            let webviews = Rc::clone(&webviews);
            let last = Rc::new(std::cell::Cell::new((0, 0)));
            overlay.connect_size_allocate(move |_, a| {
                let size = (a.width(), a.height());
                if last.replace(size) == size {
                    return;
                }
                let webviews = Rc::clone(&webviews);
                glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
                    let (w, h) = (f64::from(size.0), f64::from(size.1));
                    if let [rail, inspector] = webviews.as_slice() {
                        let _ = rail.set_bounds(rect(0.0, RAIL_W, h));
                        let _ = inspector.set_bounds(rect(w - INSPECTOR_W, INSPECTOR_W, h));
                    }
                    println!(
                        "linux_layering: docked panels placed for {}x{}",
                        size.0, size.1
                    );
                    glib::ControlFlow::Break
                });
            });
        }

        // Native presses on the map. In overlay layout the webview takes
        // them; in docked layout the gap between the panels gets them
        // (decision 0009).
        area.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
        area.connect_button_press_event(|_, e| {
            let (x, y) = e.position();
            println!("linux_layering: map received a native press at {x:.0},{y:.0}");
            glib::Propagation::Stop
        });

        let map = Rc::new(RefCell::new(Map::new()));

        // Paint the last map frame; GTK draws the webview over it.
        {
            let map = Rc::clone(&map);
            area.connect_draw(move |widget, cr| {
                let map = map.borrow();
                if let Some(image) = &map.image {
                    let scale = f64::from(widget.scale_factor());
                    cr.scale(1.0 / scale, 1.0 / scale);
                    if cr.set_source_surface(image, 0.0, 0.0).is_ok() {
                        let _ = cr.paint();
                    }
                }
                glib::Propagation::Proceed
            });
        }

        // One frame per tick of GTK's frame clock, on the main thread. A
        // default-priority timer would starve GTK's redraw (which runs at a
        // lower priority) whenever a frame takes longer than the timer.
        {
            let map = Rc::clone(&map);
            area.add_tick_callback(move |area, _clock| {
                let scale = area.scale_factor().max(1) as u32;
                let a = area.allocation();
                let (w, h) = (
                    a.width().max(0) as u32 * scale,
                    a.height().max(0) as u32 * scale,
                );
                map.borrow_mut().frame(w, h);
                area.queue_draw();
                glib::ControlFlow::Continue
            });
        }
        {
            let map = Rc::clone(&map);
            glib::timeout_add_seconds_local(2, move || {
                map.borrow_mut().report();
                glib::ControlFlow::Continue
            });
        }

        let started = Instant::now();
        let mut resized = false;
        let mut captured = false;
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(250));
            let secs = started.elapsed().as_secs();
            if !captured && secs >= args.capture_at {
                captured = true;
                if let Some((mut image, scale)) = self_capture(&overlay, &args.out) {
                    // Logical size; `pixel` converts to physical.
                    let h = image.height() / scale;
                    let w = image.width() / scale;
                    // Top middle: map only (overlay) or the gap
                    // (docked). Middle: map under the translucent panel
                    // (overlay) or the gap (docked). Inside the opaque
                    // panel's magenta patch: page only.
                    let map_px = pixel(&mut image, scale, w / 2, h / 10);
                    let blend_px = pixel(&mut image, scale, w / 2, h / 2);
                    let patch_x = if args.docked {
                        w - INSPECTOR_W as i32 + 16 + 32
                    } else {
                        w - 24 - 260 + 16 + 32
                    };
                    let patch_y = if args.docked { h - 16 - 32 } else { h - 24 - 16 - 32 };
                    let patch_px = pixel(&mut image, scale, patch_x, patch_y);
                    println!(
                        "linux_layering: self-capture {w}x{h} scale={scale} map={map_px:?} middle={blend_px:?} patch={patch_px:?} (patch expected [255, 0, 255])"
                    );
                }
            }
            if !resized && secs >= args.resize_at {
                resized = true;
                window.set_inner_size(LogicalSize::new(1000.0, 700.0));
                println!("linux_layering: resized to 1000x700 (logical)");
            }
            if secs >= args.secs {
                *control_flow = ControlFlow::Exit;
            }
            if let Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } = event
            {
                *control_flow = ControlFlow::Exit;
            }
        });
    }
}
