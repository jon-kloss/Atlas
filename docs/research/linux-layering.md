# How the native map and the web layer can share a window on Linux

Issue #120 (research, with a prototype). Date: 2026-12-11.

## 1. Result in one paragraph

**Recommended route: route 3, the map as a GTK widget under the webview.** wgpu renders the map offscreen and a `gtk::DrawingArea` paints it; the WebKitGTK webview sits above it in a `gtk::Overlay`. GTK composes both into one window surface, so there is no stacking fight between a swap chain and the webview, no compositor is needed and the same code runs on X11 and Wayland. The prototype (`crates/atlas-app/examples/linux_layering.rs`) showed a transparent page with a translucent and an opaque panel over a moving wgpu city on **X11** (Xvfb, with and without the picom compositor) and on **Wayland** (headless Sway and headless Weston), in **overlay and docked layout**, with pointer presses reaching the page and its panels (overlay), the map and the docked panels (docked), a resize followed, and an in-process self-capture that reads the composed window on both display servers without any prompt. The prototype copies each frame through the CPU; that is the correctness path, not the performance path. Its cost on real hardware is unknown, and a zero-copy variant (Vulkan memory shared with GTK's GL context) is the main follow-up. Everything ran on a software renderer in a container: nothing here says the route works on a real Linux desktop with a GPU (section 8).

## 2. Machine, packages and how things were checked

| Item | Value |
| --- | --- |
| Host label | `cloud-linux` (cloud container, not a desktop) |
| OS | Ubuntu 24.04.5 container, Linux 6.18 kernel |
| CPU and cores | Intel Xeon @ 2.10 GHz, 4 cores |
| GPU | none; Mesa 25.2.8 llvmpipe (LLVM 20.1.2), software Vulkan 1.4 |
| Rust | 1.100.1 |
| GTK | 3.24.41 (`libgtk-3-0t64` 3.24.41-4ubuntu1.3) |
| WebKitGTK | 2.52.6 (`libwebkit2gtk-4.1-0` 2.52.6-0ubuntu0.24.04.2) |
| X11 | Xvfb 21.1.12, picom 10.2 (`--backend xrender`), xdotool 3.20160805.1, ImageMagick 6.9.12 |
| Wayland | Sway 1.9 (wlroots 0.17.1, `WLR_BACKENDS=headless`, `WLR_RENDERER=pixman`), grim 1.4.0; Weston 13.0.0 (`--backend=headless --renderer=pixman --debug`), `weston-screenshooter` |
| Crates | Tauri 2.13.0, tauri-runtime-wry 2.13.0, tao 0.38.0, wry 0.58.2, gtk 0.19.0, webkit2gtk 3.1.0, wgpu and wgpu-hal 31.0.1 (all from `Cargo.lock` on `main`) |

Each claim below is marked **run** (done in this container), **read** (read in the source named, not run) or **not verified**. Library claims cite the crate and file at the version in `Cargo.lock` (crates.io sources, which match the upstream tags `tao-v0.38.0`, `wry-v0.58.2`, `tauri-v2.13.0`, `wgpu-v31.0.1`); GTK claims cite the GTK 3.24.41 release source from the Ubuntu archive.

## 3. Why the M0 shell fails on Linux (read, confirms `overlay-linux.md`)

- tao hands wgpu the toplevel's own surface: the X11 window id or the toplevel `wl_surface` (`tao` 0.38.0 `src/platform_impl/linux/window.rs:949-966`, `raw_window_handle_rwh_06`).
- Tauri packs its webviews into the same GTK window: a `gtk::Fixed` subclass (`WebviewContainer`) inside tao's default vertical box (`tauri-runtime-wry` 2.13.0 `src/window/linux.rs:107-118`), and each child webview is built with `build_gtk` into that container (`src/lib.rs:5507-5511`); the full-window "content" webview goes into the box itself (`src/lib.rs:5533-5536`).
- So GTK's drawing of the webview and the Vulkan swap chain write to one X window or one `wl_surface`. Whoever presents last wins; with a map frame every refresh, the map always wins. No setting fixes this: the map needs a different home.

## 4. The routes against the criteria

| Criterion | 1. X11 child window | 2. Wayland subsurface | 3. GTK widget under the webview | 4. Docked layout | 5. Two windows | 6. Renderer in the webview |
| --- | --- | --- | --- | --- | --- | --- |
| Works on X11 | Map: yes. Translucent web layer over it: **not verified**, likely not (see 4.1) | No | **Yes (run, Xvfb, with and without a compositor)** | Follows the map route; with route 3 **yes (run)** | Needs a compositing manager for a transparent window; positioning works | Where WebKitGTK gives WebGL2 or WebGPU (not run here) |
| Works on Wayland | No | Plausible (read), not tried | **Yes (run, Sway and Weston headless)** | With route 3 **yes (run)** | Toplevels cannot be positioned; only a GTK popup mapped as a subsurface (4.5) | Same as X11 |
| Per-frame cost | None extra (own swap chain) | None extra; compositor blends | CPU variant: read-back + copy of the whole map each frame (measured only on llvmpipe). GL variant: none extra beyond GTK drawing one texture (read) | Same as the map route | None extra | WebGL in WebKitGTK can fall back to slow paths (SDD 22) |
| Input and decision 0009 | Overlay: webview window on top takes input, forwarding as now. Docked: map window takes native X events | Parent surface on top takes input; same as now | Overlay: webview on top takes all input, forwarding unchanged (run). Docked: presses in the gap reach the map widget natively, presses on a panel reach its page (run) | Docked input path works (run, X11 and Sway) | Popup takes input; map window gets native events where the popup's input region is empty | No forwarding needed |
| Docked layout with it | Yes: opaque child webviews beside the map window need no transparency | Yes | **Yes, same widget tree (run)** | (this is it) | Yes | n/a |
| `unsafe` and platform code | Raw Xlib or XCB handle for wgpu, XID lookup, stacking calls; 3 to 5 blocks, X11-only file (estimate) | Foreign `wl_display`, new `wl_surface` and `wl_subsurface`, raw handle for wgpu; 4 to 6 blocks, Wayland-only file (estimate) | CPU variant: **none** (the prototype has no `unsafe`). GL zero-copy variant: Vulkan export and GL import, about 5 to 8 blocks in one Linux file (estimate) | Same as the map route | Wayland variant: one FFI call for the map surface; X11: window tracking | None in Rust |
| Needs from Tauri, tao, wry | A native child window and its handle; wry `build_as_child` is X11 only (`wry` 0.58.2 `src/lib.rs:77-78`, `1540`) | `gdk_wayland_window_get_wl_surface` (tao already calls it), the GDK `wl_display` | `Window::default_vbox()` (`tauri` 2.13.0 `src/window/mod.rs:1821`) to wrap Tauri's webview container in a `gtk::Overlay`; no change to Tauri (read, not run in a Tauri app) | Same | A second Tauri window per platform rules | Exists (#16) |
| CI testability | Xvfb only | A headless compositor (Sway or Weston) | **Xvfb and headless Sway or Weston, both shown here; the in-process self-capture gives a pixel check** | Same | Xvfb, headless compositor | Exists in M0 |
| Verdict | Docked only, X11 only | Fallback if route 3 fails on real compositors | **Recommended** | Comes free with route 3 | Not recommended | Jon's choice only; contradicts SDD 18.8 and 22 |

### 4.1 Route 1: a child X11 window for the map (read, not run)

- wgpu needs its own X window: a native child created with Xlib or x11rb, or a GTK widget made native (`gdk_window_ensure_native`) whose XID goes into a raw `XlibWindowHandle`. Its handle and display pointer go through `unsafe` (`create_surface_unsafe`).
- An X child window always covers its parent's own drawing, and GTK draws a WebKitGTK webview into the parent unless the webview gets its own native window. The webview would therefore have to be a sibling child window stacked above the map (wry's X11-only `build_as_child` makes such a window; `wry` 0.58.2 `src/webkitgtk/mod.rs:1002-1010` moves and resizes it). Whether the X server blends a 32-bit sibling window over the map window with alpha (needed for translucent panels) is **not verified**; core X has no alpha between siblings and Composite only blends toplevels for the compositing manager. Without it, route 1 gives docked layout only.
- X11 only; GNOME and KDE default to Wayland.

### 4.2 Route 2: a Wayland subsurface below the window (read, not run)

- GTK 3.24.41 exposes the toplevel `wl_surface` (`gdk/wayland/gdkwindow-wayland.c:5118`, `gdk_wayland_window_get_wl_surface`); a client can bind `wl_subcompositor` on GDK's display (wayland-client 0.31 can wrap a foreign display, `unsafe`), make a new `wl_surface` with a `wl_subsurface` placed below the parent, set it desynchronised and hand it to wgpu. The compositor then blends the parent (GTK's drawing, webview included) over the map wherever the parent is transparent.
- Needs the whole GTK window painted with an alpha visual and a transparent background over the map, and no opaque region covering it (tao sets the RGBA visual and app-paintable when the window is transparent: `tao` 0.38.0 `src/platform_impl/linux/window.rs:141-153`). Client-side decorations and their shadow offset the content, so the subsurface position has to follow GTK's window geometry; a resize changes both surfaces in separate commits and may flicker (not verified).
- Zero extra copy, compatible with the swap-chain thread (Vulkan WSI on Wayland runs its own event queue; not verified). Wayland only, so X11 still needs another route.

### 4.3 Route 3: the map as a GTK widget under the webview (run)

Widget tree in the prototype (`examples/linux_layering.rs`):

```
GtkApplicationWindow (tao)
  GtkBox (tao's default vbox, where Tauri puts its webview container)
    GtkOverlay
      GtkDrawingArea              map: paints the last wgpu frame
      overlay child:
        overlay layout: GtkBox    one webview, transparent background, whole window
        docked layout:  GtkFixed  two opaque webviews at the edges, input passes through the gap
```

- **Composition.** WebKitGTK with a transparent background (`wry` 0.58.2 `src/webkitgtk/mod.rs:297-299` sets RGBA 0,0,0,0) is drawn by GTK over the map widget inside one window surface. The window itself is opaque; no RGBA visual, no compositing manager (shown: identical result on Xvfb with and without picom).
- **CPU copy variant (prototyped).** `Renderer` with `RenderTarget::Offscreen` draws the demo city, `read_pixels` reads it back, the RGBA rows become a cairo ARGB32 image, and the drawing area paints it. Costs per frame: one GPU-to-CPU read of the whole map, one pixel swizzle (avoidable by rendering BGRA), one cairo paint, and then whatever GTK does to show the window (X11: put the image to the server; Wayland: an `wl_shm` buffer). At 2560 x 1440 that is about 14.7 MB per step per frame. Real-hardware cost: **not measured**.
- **GL zero-copy variant (read, not built).** GTK 3.24 paints a whole window through GL once the window has a GL paint context, and then draws a `GtkGLArea` texture without reading it back (`gdk/gdkwindow.c:2965`, `gdk/gdkgl.c:310-330, 420-432`); otherwise `gdk_cairo_draw_from_gl` falls back to `glReadPixels`. Two ways to get the map into that texture:
  - wgpu's GL backend on GTK's own GL context: `wgpu-hal` 31.0.1 `gles::Adapter::new_external` takes a loader function and an already current context (`src/gles/egl.rs:1107-1121`). All map rendering then runs on the main thread inside the GLArea's render callback, and the GL backend has fewer features than Vulkan.
  - Vulkan rendering with exported memory imported into GTK's GL context. wgpu-hal 31.0.1 enables `VK_KHR_external_memory_fd` and `VK_EXT_external_memory_dma_buf` when present (`src/vulkan/adapter.rs:1543-1550`) and can wrap raw images (`src/vulkan/device.rs:312`, `texture_from_raw`; `wgpu` 31.0.1 `src/api/device.rs:393`, `create_texture_from_hal`) or import a dmabuf (`src/vulkan/device.rs:590`, `texture_from_dmabuf_fd`). It has no export call, so the image and its memory would be created with `ash` behind `as_hal`. GTK 3.24's GL is GLX on X11 (`gdk/x11/gdkglcontext-x11.c` has no EGL path) and EGL on Wayland, so `GL_EXT_memory_object_fd` with `GL_EXT_semaphore_fd` is the import that works on both; EGL dmabuf import works on Wayland only. Driver support on NVIDIA, AMD and Intel: **not verified**.
- **Tauri.** Tauri 2.13 gives the window's default box on Linux (`tauri` 2.13.0 `src/window/mod.rs:1807-1823`, `gtk_window()` and `default_vbox()`, main thread only). The shell can take Tauri's webview container out of that box, put a `gtk::Overlay` in its place with the map widget as main child, and add the container back as the overlay child with input pass-through. tauri-runtime-wry finds the container through `ancestor(WebviewContainer)` (`src/window/linux.rs:127-136`), which still holds after the move. **Read only**: the prototype uses tao and wry directly, not a Tauri app.
- **Main thread.** GTK calls must run on the main thread. The prototype renders from the GTK frame clock's tick callback. Two traps showed up and are worth keeping: a default-priority timer that renders starved GTK's redraw (priority 120) so the window never repainted, and a default-priority idle callback starved GTK's idle (priority 200) so docked panels did not move after a resize on X11. Both are fixed in the prototype; the lesson is that per-frame work on the main thread must stay short.

### 4.4 Route 4: docked layout (run with route 3)

- Docked layout needs the map in its own surface exactly like the overlay (`docked-linux.md`); with route 3 the map widget is that surface and nothing else changes. The prototype's `--docked` mode puts two opaque webviews (72 px rail, 420 px inspector, as `layout::docked_rects`) into a `gtk::Fixed` above the map, the same container type Tauri uses, positioned with wry's `set_bounds` (`wry` 0.58.2 `src/webkitgtk/mod.rs:997-1020`).
- The Fixed must be an input pass-through overlay child (`gtk_overlay_set_overlay_pass_through`), or GTK gives the gap's presses to the Fixed and the map never sees them. With it, a press in the gap reached the map widget and a press on the inspector reached its page, on X11 and Sway (decision 0009, run). Presses on the rail were not sent. tao reads its window events from the toplevel, so events the map widget does not stop still reach the shell's input plugin (read, not run).
- Since route 3 gives both layouts, docked becomes a user choice on Linux, not the only fallback.

### 4.5 Route 5: two windows (read, not run)

- X11: a second undecorated, transparent toplevel kept over the main window works only with a compositing manager (an ARGB toplevel is black without one), and it has to follow every move, resize, minimise and workspace change of the main window.
- Wayland: clients cannot position toplevels, so a second toplevel cannot be kept over the first. GTK 3.24 maps a `GDK_WINDOW_TEMP` window that is transient for a mapped parent, and is not a grabbing popup, as a `wl_subsurface` of the parent, positioned relative to it (`gdk/wayland/gdkwindow-wayland.c:3138-3163`, `1595-1607`). A popup-type GTK window holding the webview would therefore sit over the main window on Wayland with public API. But the main window's surface would still carry both GTK's drawing and the swap chain, so the map still needs its own surface (route 2 or 3). Not recommended: two windows add focus, input-method and accessibility problems that one window does not have.

### 4.6 Route 6: the renderer in the webview (read)

Exists from M0 (#16, decision 0016). Works wherever WebKitGTK offers WebGL2 or WebGPU, with no platform code. It contradicts SDD 18.8 ("The map never renders inside the webview") and SDD 22 (the WebKitGTK WebGL warning). Listed as a fallback that only Jon can choose; not needed if route 3 holds on real hardware. Not run in this story.

## 5. The prototype and its results (run)

`crates/atlas-app/examples/linux_layering.rs`: tao 0.38 and wry 0.58.2 through `tauri_runtime_wry` (the versions Tauri 2.13 uses), the shell's demo city (the M0 demo city at the time; since #106 the synthetic city of `atlas_app::DEMO_BUILDINGS` buildings drawn through `MapRenderer`) on the shell's orbit at 20 times speed, a page with a translucent panel (alpha 0.55) over the middle and an opaque panel with a magenta patch on the right, and a full-window input layer that posts `pointerdown x y` to Rust. It resizes itself to 1000 x 700 after `--resize-at` seconds (default 8; the scripts pass 10) and draws its own widget tree into an image after `--capture-at` seconds (default 5; the scripts pass 6). The panels post their own presses (`opaque panel pointerdown`, `rail pointerdown`, `inspector pointerdown`). Outside Linux it is an empty `main`. It adds `gtk = "0.19.0"` as a Linux-only dev-dependency of `atlas-app`, the version tao and wry already use. No `unsafe`.

Commands (from the repository root, Ubuntu 24.04; package names as installed here):

```
sudo apt-get install -y libwebkit2gtk-4.1-dev mesa-vulkan-drivers xvfb picom xdotool imagemagick sway grim weston
```

```
cargo build --release -p atlas-app --example linux_layering
```

```
cargo build --release --manifest-path docs/research/linux-layering/tools/vclick/Cargo.toml
```

```
sh docs/research/linux-layering/scripts/run-x11.sh target/release/examples/linux_layering docs/research/linux-layering/x11-overlay
```

```
sh docs/research/linux-layering/scripts/run-x11.sh target/release/examples/linux_layering docs/research/linux-layering/x11-docked --docked
```

```
NO_COMPOSITOR=1 sh docs/research/linux-layering/scripts/run-x11.sh target/release/examples/linux_layering docs/research/linux-layering/x11-overlay-no-compositor
```

```
sh docs/research/linux-layering/scripts/run-wayland.sh target/release/examples/linux_layering docs/research/linux-layering/sway-overlay docs/research/linux-layering/tools/vclick/target/release/vclick
```

```
sh docs/research/linux-layering/scripts/run-wayland.sh target/release/examples/linux_layering docs/research/linux-layering/sway-docked docs/research/linux-layering/tools/vclick/target/release/vclick --docked
```

```
sh docs/research/linux-layering/scripts/run-weston.sh target/release/examples/linux_layering docs/research/linux-layering/weston-overlay
```

```
sh docs/research/linux-layering/scripts/run-weston.sh target/release/examples/linux_layering docs/research/linux-layering/weston-docked --docked
```

These are the exact commands that produced the committed files (the scripts' compositor logs and runtime folders were deleted afterwards, and the repository path was cut from `run.log`). A tester can write to any other folder instead; the scripts make it absolute. Every script presses twice: at (640, 100), which is the input layer in overlay layout and the map gap in docked layout, and at (1100, 300), which is the opaque right panel or the docked inspector.

The X11 script also takes `NO_COMPOSITOR=1` to skip picom. `tools/vclick` is a 60-line test client that holds one wlroots virtual pointer open and clicks each given point (`vclick 1400 900 640 100 1100 300`); `wlrctl` was tried first, but its pointer device exists only for the instant of the click, so GTK never binds a pointer and the click is lost; a second `vclick` process for the second press was lost the same way, hence one device for all presses. It is not part of Atlas and not in the workspace. Weston gets no input (no injection tool here).

Results (screenshots and logs in `docs/research/linux-layering/`):

| Case | Panels over a moving map | Pointer presses | Resize | Self-capture (map, middle, patch) |
| --- | --- | --- | --- | --- |
| X11, picom, overlay | yes: `x11-overlay/x11-1.png`, `x11-2.png` (133,811 pixels differ a second apart) | `page received pointerdown 640 100`, `page received opaque panel pointerdown` | `x11-resized.png` | `[7,11,24]`, `[73,58,33]` (map through the translucent panel), `[255,0,255]` |
| X11, no compositor, overlay | yes, same picture: `x11-overlay-no-compositor/` | both reached the page | yes | `[7,11,24]`, `[108,83,33]`, `[255,0,255]` |
| X11, picom, docked | yes: `x11-docked/` | `map received a native press at 640,100`, `page received inspector pointerdown` | panels follow: `x11-resized.png` | `[7,11,24]`, map colour `[138,94,0]`, `[255,0,255]` |
| Sway, overlay | yes: `sway-overlay/wayland-1.png`, `wayland-2.png` (133,790 pixels differ) | both reached the page | `wayland-resized.png` | `[7,11,24]`, `[102,79,33]`, `[255,0,255]` |
| Sway, docked | yes: `sway-docked/` | map press natively, inspector press in its page | panels follow | `[7,11,24]`, `[137,93,0]`, `[255,0,255]` |
| Weston, overlay | yes: `weston-overlay/weston-1.png`, `weston-2.png` (GTK client-side decorations visible; the second is after the resize) | not sent | yes (`weston-2.png`) | `[7,11,24]`, `[73,58,33]`, `[255,0,255]` |
| Weston, docked | yes: `weston-docked/` | not sent | yes | `[7,11,24]`, `[141,96,0]`, `[255,0,255]` |
| X11, `GDK_SCALE=2`, overlay (one manual run, Xvfb 2800 x 1800, not committed) | yes | not sent | not run | `scale=2`, a 2560 x 1600 capture with the map at full size, `[7,11,24]`, `[73,58,33]`, `[255,0,255]` |

The middle value varies between runs because the map turns under the probe point; any dark blue-grey is the map's ground, any orange or brown mix is a district, seen through the panel in overlay layout.

Frame numbers, all on llvmpipe in a release build and **not a measurement of anything real**: about 15 to 19 frames per second at 1280 x 800, of which about 45 to 60 ms per frame is the read-back (mostly waiting for the software rasteriser to finish) and about 2.2 to 3 ms the RGBA to cairo copy; about 1.7 ms at 1000 x 700, about 8.5 ms at 2560 x 1600 (the `GDK_SCALE=2` run, 70 ms read-back). The read-back currently blocks the main thread.

## 6. The layout decision and the self-test on Linux

- **In-process capture (run).** With route 3 everything visible in the window is GTK's own drawing, so drawing the overlay's widget tree into an image (`gtk_widget_draw`) reads the composed result without any display-server call, permission or prompt. It worked identically on X11, Sway and Weston, and the existing classifier's colours fall out cleanly (magenta patch in the opaque panel, map colours elsewhere). This is the stated basis for a Linux self-test: an in-process capture, not a screen capture.
- **What it cannot see.** The compositor (irrelevant for route 3, which needs none) and anything WebKitGTK draws outside GTK's drawing path. WebKitGTK's accelerated compositing on a real GPU was almost certainly not active here (no DRI3 on Xvfb, no hardware EGL on the pixman compositors), so whether `gtk_widget_draw` still sees the page with hardware acceleration on is **not verified**.
- **X11 screen capture (run).** `XGetImage` on the toplevel's XID reads the window as the X server has it: `x11-*/x11-window-xgetimage.png` (ImageMagick `import -window <id>`). Needs Xlib or XCB, so `unsafe` or a new dependency; route 3 does not need it.
- **Wayland screen capture (read).** A client cannot read other surfaces or the composed output; the only general way is the `xdg-desktop-portal` Screenshot interface, which asks the user. wlroots' screencopy protocol works on Sway (grim uses it) but not on GNOME or KDE. So no prompt-free screen capture exists on Wayland.
- **Proposed rule.** On Linux with route 3: layout `auto` means overlay, confirmed by the in-process self-test; if the test reads the map where the panel should be or the reverse, docked layout, as on the other systems. `--layout` and the setting override it, and `atlas doctor` reports "self-test (in-process GTK capture)".

## 7. The recommended route and the existing design

- **Docked layout:** works with the same widget tree (run).
- **4 ms input path (SDD 19, overlay only):** unchanged in shape: the full-window webview receives every event and forwards it over IPC to the main thread (run: a press reached the page and Rust). The risk is the main thread itself: with route 3 it also paints the map. In the prototype a frame holds it for the whole GPU wait, which would break the budget. The product version has to wait for the GPU on a worker (`map_async` and `poll` there) and leave the main thread only a texture or image swap and GTK's paint. Whether the CPU-copy paint at 2560 x 1440 fits beside 4 ms forwarding is **not measured**; the GL variant draws one texture and should not matter.
- **Decision 0025 (swap-chain thread):** route 3 has no swap chain to acquire or present, and GTK's frame clock paces frames without blocking. The thread's purpose (the main thread never waits for the display) carries over as "the main thread never waits for the GPU": a worker waits for the read-back or the GPU fence. `surface_thread.rs` would not be used on Linux. The GL variant that renders inside the GLArea callback runs on the main thread by construction.
- **Decision 0002 (physical pixels):** the prototype sizes the renderer as the widget allocation times GTK's integer scale; with `GDK_SCALE=2` on Xvfb it rendered 2560 x 1600 for a 1280 x 800 window and the self-capture matched (run). GTK 3 has no fractional scale; on a fractional Wayland output the compositor rescales the window. Not verified on a real HiDPI screen.
- **`unsafe` (QUESTIONS 13):** CPU-copy route: none. GL zero-copy route: an estimated 5 to 8 `unsafe` blocks (Vulkan image and memory export through `ash`, `create_texture_from_hal`, GL memory-object and semaphore import through `glow`), all in one Linux-only file of the shell such as `crates/atlas-app/src/map_widget/platform_linux_gl.rs`. Routes 1 and 2 need 3 to 6 blocks each in their own files.

## 8. Not verified

Everything below needs a real Linux desktop with a GPU. Jon has none (decision 0001); these stay owed before 1.0.

- Route 3 on GNOME (Mutter) and KDE (KWin) on Wayland, and on a real X11 session with a window manager.
- NVIDIA, AMD and Intel drivers; WebKitGTK with hardware-accelerated compositing; whether the in-process self-capture sees accelerated page content.
- Frame rate, read-back and copy cost, and input latency of the CPU-copy route at 2560 x 1440; anything about the GL zero-copy variant (not built).
- `GL_EXT_memory_object_fd` and Vulkan memory export on each driver.
- Fractional scaling, HiDPI, flicker on resize, multi-monitor moves.
- Routes 1, 2 and 5 (read only), including whether X11 blends a 32-bit child window over a sibling.
- The Tauri wrapping of the webview container in a `gtk::Overlay` (read only; the prototype is tao and wry).
- Keyboard focus and input methods with the overlay layout on Linux.

## 9. Proposed follow-up stories

In order; sizes as the backlog uses them.

1. **Linux map widget in the shell, CPU copy (size:m).** Wrap Tauri's webview container in a `gtk::Overlay` with a map `DrawingArea` (section 4.3), render offscreen, read back on a worker, paint from the frame clock; overlay and docked layout from the same tree; keep macOS and Windows untouched. Tests: Xvfb and headless Sway smoke runs of `--overlay-check` in CI.
2. **Linux in-process self-test (size:s).** Classify `gtk_widget_draw` captures with the existing classifier; `atlas doctor` and `--overlay-check` report it; replace the "assumed docked on Linux" rule.
3. **Linux layering CI job (size:s).** Install Xvfb, picom, Sway and grim on the Ubuntu runner, run the shell on X11 and Wayland, assert the self-test reading and one forwarded press. Gives a regression guard without a desktop.
4. **Spike: zero-copy map texture on Linux (size:m).** `GtkGLArea` plus Vulkan memory exported and imported through `GL_EXT_memory_object_fd`, falling back to the CPU copy; report driver support and cost. Needs a real GPU to mean anything; can be built and smoke-tested on llvmpipe if Mesa exposes the extensions.
5. **Linux measurements on a real desktop (size:s, needs a machine).** Frame, input and shell-frame benchmarks with route 3 on GNOME Wayland and one X11 session, filling the Linux gate rows.
6. **Held: Wayland subsurface spike (size:m).** Only if route 3 fails on real compositors.

## 10. Questions for Jon

1. Route 3 works in the container on both display servers. Should follow-ups 1 to 3 (all testable headless) run inside M1, with 4 and 5 held until a Linux machine with a GPU exists? (The working assumption was to hold all Linux layering work; this result makes the headless part cheap.)
2. Is the CPU-copy version acceptable as the first shipped Linux path, knowing it may miss 60 frames per second at 2560 x 1440 on weak GPUs (not measured), with the zero-copy version as the planned upgrade?
3. Is an in-process GTK capture an acceptable "compositing self-test" on Linux for SDD 18.8? It sees everything route 3 draws but not the system compositor.
4. How should the Linux rows be measured before 1.0: a borrowed Linux desktop, a cloud machine with a GPU, or accepted as missing longer?

## 11. Assumptions relied on (from the story)

- Linux layering implementation is held; M1 builds and tests on Linux in CI and the shell still reports Linux layering as not working. This story changed nothing in the shell.
- Route 6 is not acceptable on Linux; docked layout with a separate map surface is the fallback (SDD 23.1). Route 3 provides that surface.
- The SDD 23.1 gap (docked layout did not exist on Linux) is recorded, not resolved; route 3 would close it if adopted.
