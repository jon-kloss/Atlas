# In-webview map: run steps and WebGPU availability (#16)

Decision 0016 asks for one measurement beside the native one: the same renderer, compiled to WebAssembly, drawing the same 1,000,000-building city in a canvas **inside** the webview and flying the same camera path. It is informational. The SDD's design (native map under a transparent webview, SDD 2 and 18.8) stands, and the default shell never loads this page.

## What runs

- `crates/atlas-web`: the synthetic city (#5), tile tree and scene (#7), the per-frame selection with the default caps (#7) and the renderer (#6), built for `wasm32-unknown-unknown` and exported through wasm-bindgen. The city is generated and the scene built **inside WebAssembly**.
- `ui/webmap.html` (`ui/src/webmap/`): a canvas of 2560 by 1440 **device pixels** (backing size set explicitly, CSS size divided by `devicePixelRatio`), with the two sample panels from #11 as ordinary HTML over it. The page uses WebGPU when the webview offers a working adapter, otherwise WebGL2 (wgpu's `webgl` backend). It prints which one to the console and in the line at the top of the page.
- `atlas-app --bench webmap-frame`: opens that page in a Tauri window sized to 2560 by 1440 physical pixels. It flies the #8 path once as warm-up and once measured, one frame per `requestAnimationFrame`. The page then posts its results to Rust, which writes `<label>-webmap-frame.json` (the #3 report format, every measurement `no_budget`) and `<label>-webmap-frame-times.csv`, and exits.

## Steps for Jon

On the M1 Mac (label `m1-mac`) and the Windows desktop (label `win-6700xt`), after the native `frame` run, under the same conditions: power plugged in, other apps closed, browsers included.

1. Update `main`. Once per machine, install the WebAssembly binding generator (the version must match `Cargo.lock`):
   `cargo install wasm-bindgen-cli --version 0.2.130 --locked`
   The `wasm32-unknown-unknown` target is installed automatically from `rust-toolchain.toml`.
2. Build the WebAssembly module (release) into `ui/public/webmap/`:
   `pnpm --dir ui install --frozen-lockfile`, then `pnpm --dir ui webmap:wasm`
   It prints the size of `atlas_web_bg.wasm`.
3. Start the dev server in one terminal: `pnpm --dir ui dev`
   (Order: build the WebAssembly module in step 2 before any bundle, and rebuild a bundle after changing `ui/`. `target/release/atlas-app` is replaced by whichever of `cargo run --release` and `pnpm --dir ui tauri build` ran last; a bundle embeds `ui/dist` as it was at build time. This step needs the `cargo run --release` build, which loads the page from the dev server.)
4. In a second terminal, run the benchmark and leave the machine alone until the window closes by itself:
   - macOS: `cargo run --release -p atlas-app -- --bench webmap-frame --host-label m1-mac`
   - Windows: `cargo run --release -p atlas-app -- --bench webmap-frame --host-label win-6700xt`

   City generation takes several seconds, and the two passes take about two minutes at 60 Hz.
5. Read the printed lines. `backend:` says `WebGPU` or `WebGL2`. The files land in `docs/reports/m0/`.
6. Send `<label>-webmap-frame.json` and `<label>-webmap-frame-times.csv` the same way as the frame reports (branch `reports/<label>-webmap` or attach to issue #15).

To just look at it, without measuring: `cargo run --release -p atlas-app -- --webmap`. A smaller city: add `--buildings 100000`.

### Checklist while it runs

- [ ] The window shows the city moving along the path. The line at the top says `WebGPU (...)` or `WebGL2 (...)`.
- [ ] The two panels are drawn over the city. The translucent one shows the city faintly through it, and the opaque one does not.
- [ ] The window is not resized or covered during the run.
- [ ] The JSON names the adapter, `params.backend`, `params.webview` and `params.webview_version`, and has `"canvas_size": "2560x1440"` and `"path_hash_matches": true`.
- [ ] If the page fails (for example, out of memory at 1,000,000 buildings), the report is still written with the reason in `notes` and the program exits with code 1. That is a result: send it.

## What the report holds

Parameters: webview kind and version, user agent, backend (`WebGPU` or `WebGL2`), canvas size, window inner size in physical pixels, scale factor, device pixel ratio, cross-origin isolation, surface format, city, seed, frames, path hash (page and native), timestamp-query support, software adapter flag.

Measurements (all `no_budget`):

| Id | What |
| --- | --- |
| `frame_interval_ms` | `requestAnimationFrame` time to the next one. **Cannot show headroom above the display rate**: a browser always paces frames to the display (vsync cannot be turned off), so this plateaus at 16.7 ms on a 60 Hz display, or less on a faster one. |
| `frames_over_16_7ms`, `frames_over_33_3ms` | Long frames by interval. |
| `cpu_frame_ms` | One `frame()` call into WebAssembly, timed by the page: selection, batching, encoding and submitting. |
| `select_ms`, `encode_ms` | Parts of that call, timed inside WebAssembly with `performance.now()`. |
| `gpu_pass_ms`, `gpu_timed_frames` | Map pass GPU time from WebGPU `timestamp-query`, where the webview offers it and the read-back works. Chromium rounds these to 100 µs by default. |
| `instances.max`, `draw_calls.max` | The per-frame counters. The same selection code as the native suite; a note says whether the caps (4,000 and 200) held. |
| `load_to_first_frame_ms` | From navigation start to the first frame submitted: loading the module, generating the city and building the scene in WebAssembly, opening the GPU and uploading. Parts: `wasm_load_ms`, `city_generate_ms`, `scene_build_ms`, `renderer_start_ms`, `upload_ms`. |
| `wasm_file_bytes` | Size of `atlas_web_bg.wasm` as loaded. |
| `wasm_heap_after_setup_bytes`, `wasm_heap_bytes` | WebAssembly memory after set-up and at the end. |
| `instance_bytes` | Instance data uploaded to the GPU. |
| `timer_resolution_ms` | The smallest `performance.now()` step observed. WebKit rounds to 1 ms unless the page is cross-origin isolated; Chromium uses 100 µs. CPU times below that step are quantised. |

## WebGPU availability per webview

Checked on 2026-12-11. The page logs the backend it actually got, and Jon's runs settle each row for his machines.

| Webview | WebGPU | Source |
| --- | --- | --- |
| WebView2 (Windows 10 and 11) | Expected yes. WebView2 is the Chromium runtime shipped with Edge, and Edge enabled WebGPU on Windows (Direct3D 12) in version 113. No WebView2-specific statement was found. | [web.dev: WebGPU supported in major browsers](https://web.dev/blog/webgpu-supported-major-browsers); [Chrome: new in WebGPU 113](https://developer.chrome.com/blog/new-in-webgpu-113); [web-features: WebGPU](https://web-platform-dx.github.io/web-features-explorer/features/webgpu) |
| WKWebView, macOS 26 (Tahoe) | Safari 26 enables WebGPU by default on macOS 26. Whether an app's WKWebView gets it too is **not confirmed**: one secondary source says WKWebView does not ship it on by default. | [WebGPU (Wikipedia)](https://en.wikipedia.org/wiki/WebGPU); [gpuweb implementation status](https://github.com/gpuweb/gpuweb/wiki/Implementation-Status); [webgpu.com: all major browsers](https://webgpu.com/news/webgpu-hits-critical-mass-all-major-browsers/) |
| WKWebView, macOS 13 to 15 | Expected no. Sources say WebGPU in Safari 26 needs macOS 26, and macOS 13 (the SDD's minimum) cannot run Safari 26. The page falls back to WebGL2. | as above; [threejsresources: browser support](https://threejsresources.com/webgpu/browser-support) |
| WebKitGTK 4.1 (Linux) | No in WebKitGTK 2.52.6 as tested in the container (the page fell back to WebGL2). No WebKitGTK release note up to 2.52.6 mentions WebGPU; a 2023 maintainer reply said it was not supported. (No Linux machine in M0, decision 0017.) | [WebKitGTK 2.52.6](https://www.webkitgtk.org/2026/08/19/webkitgtk2.52.6-released.html); [webkit-gtk list: no flag for WebGPU](https://www.mail-archive.com/webkit-gtk@lists.webkit.org/msg03883.html) |

Secure context: WebGPU needs one. The dev server (`http://localhost:5173`), `http://tauri.localhost` (Windows) and `tauri://localhost` (macOS) are expected to count as secure. Not confirmed on Jon's machines; the backend line shows what happened.

## WebGL2 notes (traps the story named)

- Instancing, uniform buffers with dynamic offsets and `Depth32Float` are all core WebGL2, and the WebGL2 run below drew the city with them.
- Reversed-Z: WebGL2 has no clip control. wgpu's GL backend rewrites clip-space depth in the shader, and the depth test with `Greater` and a clear of 0 worked in the WebGL2 run below. Depth precision is that of a remapped range, not true reversed-Z: far-away z-fighting would show here first.
- wgpu asks WebGL2 only for WebGL2's own limits (`Limits::downlevel_webgl2_defaults` at the adapter's texture size), because WebGL2 cannot meet wgpu's defaults.
- WebGL2 has no timestamp queries in wgpu, so a WebGL2 run has no GPU times.
- Chromium logged "GPU stall due to ReadPixels" in the WebGL2 run below. This is a performance warning from Chromium's GL driver layer during presentation. Its cost on real GPUs is not known.

## What was run in the cloud container (not results)

Headless Chromium 158 (Playwright) with the SwiftShader software GPU, a city of 20,000 buildings, 60 frames, a 640 by 360 canvas, served from `ui/dist`. Pass or fail only; the timings are from a software adapter and mean nothing:

- **WebGPU** (`--enable-unsafe-webgpu --use-webgpu-adapter=swiftshader`): backend `BrowserWebGpu`. The city drew and the path hash matched the native one. Instances peaked at 1,383, draw calls at 41. GPU time: none. Every timestamp read-back was rejected by Chromium (`mapAsync`: "A valid external Instance reference no longer exists"). A 20-line WebGPU script without wgpu shows the same rejection as soon as a canvas context is configured, and no rejection without one, so it is a headless-Chromium behaviour rather than an Atlas fault. Whether GPU times work in WebView2 or WKWebView is **not verified**.
- **WebGL2** (WebGPU disabled): backend `Gl`, adapter "ANGLE (SwiftShader)". The city drew, with the same counters as WebGPU.
- **1,000,000 buildings, 2560 by 1440 canvas, 30 frames**, headless Chromium: both WebGPU and WebGL2 ran. Load to first frame was about 6.2 s (city generation about 5.2 s in WebAssembly), the WebAssembly heap about 207 MB (WebGPU) and 230 MB (WebGL2), instance data 58 MB, at most 4,000 instances and 105 draw calls per frame.
- **WebKitGTK 2.52.6 inside the real shell** (`atlas-app --bench webmap-frame` under Xvfb, Mesa llvmpipe, 20,000 buildings, 60 frames, 640 by 360): backend WebGL2 (no WebGPU), the report and CSV were written and the path hash matched. WebKit reported the adapter as "Apple GPU": it masks the WebGL renderer string, so a software rasteriser cannot be recognised there. `performance.now()` stepped by 1 ms.

Nothing visual or timed was verified in WebView2, WKWebView or WebKitGTK.
