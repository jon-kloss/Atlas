# Native map versus map in the webview: side by side (decision 0016)

Facts and numbers only. The recommendation belongs to the orchestrator and the decision to Jon. The SDD's design (native renderer under a transparent webview, SDD 2 and 18.8) stands until Jon decides otherwise.

The three ways of drawing the same 1,000,000-building city, flying the same 3,600-frame camera path (`crates/atlas-scene/src/camera_path.rs`, the same `path_hash`) at 2560 by 1440 physical pixels:

- **Native bare** (#8, `atlas-bench frame`): the renderer in its own window, vsync off. This is the gate number (decision 0003).
- **Native under overlay** (#14, `shell-frame`): the same renderer under the transparent Tauri webview.
- **In webview** (#16, `atlas-app --bench webmap-frame`): the same renderer compiled to WebAssembly, drawing into a canvas inside the webview, paced by `requestAnimationFrame`.

## Numbers

"Not measured" means no report from that machine is in `docs/reports/m0/` yet. Fill in each cell from the named report file. Numbers from the cloud container (software adapters) are never entered here.

| Measure | Native bare (#8) | Native under overlay (#14) | In webview (#16) |
| --- | --- | --- | --- |
| Report, M1 Mac | `m1-mac-frame.json`: not measured | `m1-mac-shell-frame.json`: not measured | `m1-mac-webmap-frame.json`: not measured |
| Report, Windows RX 6700 XT | `win-6700xt-frame.json`: not measured | `win-6700xt-shell-frame.json`: not measured | `win-6700xt-webmap-frame.json`: not measured |
| Graphics API | Metal / DX12 | Metal / DX12 | WebGPU or WebGL2 (`params.backend`) |
| Vsync | off (present mode in report) | off where allowed | **always on**: the browser paces frames |
| Frame time, p99 and max | `frame_ms.window` | (#14) | `frame_interval_ms`: cannot go below the display period, see below |
| Long frames over 16.7 / 33.3 ms | from `-frame-times.csv` | (#14) | `frames_over_16_7ms`, `frames_over_33_3ms` |
| CPU time per frame | `select_ms` (selection only) | (#14) | `cpu_frame_ms` (selection, batching, encoding, submit), `select_ms`, `encode_ms` |
| GPU time, map pass | `gpu_pass_ms` (offscreen run) | (#14) | `gpu_pass_ms` where `timestamp-query` works (WebGPU only) |
| Instances / draw calls, max | `instances.max`, `draw_calls.max` | (#14) | same counters, same selection code |
| City generation and scene build | `city_generate_s`, `scene_build_s` | n/a | `city_generate_ms`, `scene_build_ms` (in WebAssembly) |
| Load to first frame | n/a | n/a | `load_to_first_frame_ms` |
| Module size | n/a | n/a | `wasm_file_bytes` (about 4.5 MB release before compression, from the container build) |
| Memory for the city | process memory (not in report) | (#14) | `wasm_heap_bytes`: about 207 MB (WebGPU) and 230 MB (WebGL2) at 1,000,000 buildings in headless Chromium in the container |

### Why the frame-time rows do not compare directly

Decision 0002 measures with vsync off. A webview cannot turn vsync off: `requestAnimationFrame` runs at the display rate, so `frame_interval_ms` plateaus at 16.7 ms on a 60 Hz display (8.3 ms at 120 Hz, as on a ProMotion panel) however fast the frame really is. It shows missed frames but not headroom. Compare instead:

- CPU per frame: `cpu_frame_ms` (web) against the native `select_ms`. The native report times selection only, with no separate encode time, so the web `select_ms` is the like-for-like pair.
- GPU per frame: `gpu_pass_ms` on both sides, where available.
- Long-frame counts: frames over 16.7 ms and 33.3 ms.

Timer resolution also differs: WebKit (WKWebView) rounds `performance.now()` to 1 ms unless the page is cross-origin isolated, and Chromium (WebView2) uses 100 µs. Each web report gives the step it observed (`timer_resolution_ms`).

## What is gained and lost by drawing in the webview

Gained:

- No input forwarding. Pointer, wheel and keys reach the map in the same page, so the 4 ms forwarding budget (SDD 19, #12) does not apply.
- No overlay tricks: no transparent window, no window-style change on Windows, no layering order, no compositing self-test, no docked fallback for a failed overlay (#11, #13).
- One code path with the snapshot viewer (SDD 15.2, 22), which needs this WebAssembly build anyway.

Lost or at risk:

- The scene data must live in the page or be shipped to it. The city, tiles and scene are built inside WebAssembly here. In the real app the graph is indexed by the native process, so its layout and instance data would have to cross into the page over IPC or be built twice. SDD 18.8 says the scene never crosses that boundary today.
- Dependence on each system's webview: WebGPU is expected in WebView2 and in Safari 26 on macOS 26, but is not confirmed for WKWebView and is expected missing on macOS 13 to 15 and in WebKitGTK. Those fall back to WebGL2 (see `webmap.md`), with no timestamp queries, a remapped depth range instead of true reversed-Z, and WebGL2's lower limits. SDD 22 already records Tauri's warning about slow WebGL paths in WebKitGTK.
- No vsync-off measurement and coarser clocks, so frame budgets can only be checked at the display rate.
- WebAssembly memory: the city and scene sit in one 32-bit heap (4 GB at most), about 207 to 230 MB at 1,000,000 buildings in the container runs, plus the browser's own GPU process.
- Start-up: the module must be loaded and compiled, about 4.5 MB in release before compression.
- WebKit masks the WebGL renderer string, so a WebGL2 report from WKWebView or WebKitGTK may not name the real GPU.

## Status

- Not measured on Jon's machines yet: every timed cell for all three columns. Steps: `docs/reports/m0/README.md` (frame) and `docs/reports/m0/webmap.md` (in webview).
- Functional only, in the cloud container: headless Chromium (SwiftShader) on WebGPU and WebGL2, and WebKitGTK 2.52.6 under Xvfb on WebGL2, all drew the city and wrote reports with matching path hashes. Their timings are from software rasterisers and are not entered above.
