# Compositing self-test and docked layout: Linux, and design notes

Story #13. Linux is out of scope for #13 (see #11 and `overlay-linux.md`); this file records what was run in the cloud container that built the story, and the design findings that hold for every system.

## Machine and what was run

| Item | Value |
| --- | --- |
| Host label | `cloud-linux` (a cloud container, not a desktop) |
| OS | Ubuntu 24.04 container, Linux 6.18 kernel |
| CPU and cores | Intel Xeon @ 2.30 GHz, 4 cores |
| GPU | none; Mesa llvmpipe (software Vulkan) |
| Display | Xvfb virtual X server, 1400 x 900, 24 bit, no window manager, no compositor |
| Date | 2026-12-11 |

Debug build with the bundled page (`cargo build -p atlas-app --features tauri/custom-protocol`), each run with `--overlay-check` for about 10 seconds, screen captured with ImageMagick `import -window root`.

## Result

| Run | `atlas layout:` line |
| --- | --- |
| child, auto | `docked (reason=assumed: the overlay is known not to work on Linux (docs/reports/m0/overlay-linux.md); not measured: no window capture method on linux (X11 would need XGetImage, Wayland a portal that prompts))` |
| child, `--layout overlay` | `overlay (reason=forced: --layout overlay)` |
| child, `--layout docked` | `docked (reason=forced: --layout docked)` |
| content, auto | same as child, auto |
| content, `--layout docked --debug-opaque-page` | `docked (reason=forced: --layout docked)` |
| child, `--layout auto`, renderer forced to fail (`WGPU_BACKEND=metal`) | `overlay (reason=assumed: the renderer did not start, so there is no map to place; not measured: nothing to measure without a map)` |

- **Self-test method on Linux: none.** No capture is attempted, no test colours are shown; the layout is assumed docked.
- **Docked webviews are placed correctly.** With the renderer forced to fail, the rail (72 px) and the inspector (420 px) appear at the window edges with the gap for the map between them (`docked/linux-xvfb-docked-webviews-only.png`).
- **With the renderer running, only the map is visible** (`docked/linux-xvfb-docked.png`), exactly as for the overlay in `overlay-linux.md`: the Vulkan swap chain presents over the whole GTK window, so docked layout on Linux needs the same separate map surface as the overlay would. This confirms route 4 in `overlay-linux.md`.
- First frame presented 330 to 840 ms after start (debug build, software rasteriser; not a measurement of anything real).
- Native input was not exercised: Xvfb has no input device here and the webviews are hidden under the map anyway.

## Design findings (all systems)

### Self-test

- The wgpu surface cannot see the webview, so only a capture of the composed window can tell. Per system:
  - **Windows**: `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)` reads the desktop window manager's composition of the window, needs no permission and works while the window is partly covered. Implemented in `crates/atlas-app/src/selftest/platform_windows.rs`, the crate's only `unsafe` code. `Windows.Graphics.Capture` would also work without a prompt but draws a yellow border and needs Direct3D interop; not needed for one still frame.
  - **macOS**: every way to read window contents (`CGWindowListCreateImage`, ScreenCaptureKit) is behind the Screen Recording permission, which prompts. The test therefore never captures unless `CGPreflightScreenCaptureAccess` (which never prompts) says access was already granted, or `--self-test-capture` asks for an attempt. A normal macOS start is "assumed". The SDD's wording ("picks the layout from a compositing self-test") holds on Windows; on macOS it becomes "assumed from platform facts, with a manual override" unless Jon accepts a permission prompt. `NSView` caching (`cacheDisplayInRect:`) needs no permission but cannot see the out-of-process WKWebView or the Metal layer, so it proves nothing.
  - **Linux**: X11 could use `XGetImage` of the window, Wayland only a portal that prompts. Not built (out of scope).
- **Start-up cost.** The test never runs before the first frame: the first green frame is the first paint, and captures start 100 ms after the page reports it has loaded. On Windows the test ends after one capture when it reads clearly; a capture of a 1280 x 800 client area is expected to take a few to a few tens of milliseconds on the main thread (not measured here). The test colours are visible for that time (a short green flash with a magenta square). macOS and Linux starts with no permission or capture method skip the test entirely and show no flash.
- **Classification** (`selftest/mod.rs`) samples the median of 5 by 5 pixels at two points and matches them to green, magenta, white or black within an RGB distance of 90, wide enough for Display P3 colour management and stray pixels; it is unit-tested with synthetic captures of a correct overlay, an opaque webview (white, grey), a black map area (inconclusive: an opaque black page or a capture without the GPU layer), a webview under the map (retried, since it is also what a capture before the first webview frame shows), blank captures, a macOS whole-window capture with a title bar at full and nominal resolution, and truncated data.

### Docked arrangement

- **(a) one map surface on the window, opaque child webviews beside it — chosen.** Two child webviews (`Window::add_child`, Tauri's `unstable` feature, already used by #11) show the same `ui/` code with a region flag (`rail` or `inspector`); the full-window webview is hidden. The renderer still draws the whole surface and the opaque panels cover its sides; the camera is fitted to the map rectangle and shifted so the city sits in its middle, so no renderer viewport change is needed. Webview bounds are set from `layout::docked_rects` on every resize; the inspector narrows first and then the rail when the window is too narrow for both and a 240 px map.
- **(b) one full-window webview, opaque except over the map — ruled out.** The page cannot be opaque in some places and see-through in others when page transparency is exactly what failed; a transparent hole in an opaque page is still transparency.
- **(c) one webview resized to cover only the panel area — limited.** One webview is one rectangle, so it can hold a single side panel (left or right, or a top or bottom bar), never the rail on the left and the inspector on the right with the map between them. It would avoid the `unstable` multi-webview API at the cost of SDD 17.1's arrangement.
- **Limit of (a).** Docked layout fixes the case where the webview is opaque (white or black page) but on top. It does not fix the case where the map's layer or swap chain is drawn **above** the webviews (macOS `--layering content` risk in `overlay-macos.md`, and Linux): the map then also covers the docked panels. Fixing that needs the map in its own native child surface (an `NSView` with its own layer, a child `HWND`, a GTK widget), which is platform code with `unsafe` and was not built. Which layering mode puts the webviews on top is what Jon's #11 runs answer.

### Native input in docked layout

- Tauri's `WindowEvent` carries no pointer or keyboard events. A `tauri_runtime_wry` plugin (`App::wry_plugin`, `unstable`) reads tao's raw window events before Tauri handles them and never consumes them (`input_plugin.rs`). Events over a webview go to the webview, so what arrives comes from the map rectangle; presses outside it are ignored anyway.
- The events drive the camera directly (`native_input.rs`, SDD 17.2 controls). **Follow-up:** when #12's input queue is merged, these events should feed it so overlay and docked layout share one controller.
- Keyboard focus: macOS makes the clicked view first responder by itself. On Windows a click on the parent window's client area leaves focus in a child webview, so a press on the map calls `SetFocus` on the window. Neither was verified here.
