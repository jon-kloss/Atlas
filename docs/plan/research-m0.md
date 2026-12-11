# M0 research notes

Facts the M0 stories rely on, checked on 2026-12-11 by research sub-agents of the orchestrator, from the crates.io and npm registries and from project source on GitHub at the tags named. docs.rs and vendor documentation sites were not reachable. **Every implementation session re-checks what it uses** (AGENTS.md rule 3); this file is a starting point, not a guarantee.

## Toolchain and CI

- Rust stable is 1.100.1 (2026-11-27). Edition 2024 is stable. Workspace MSRV floor is 1.95 (set by sysinfo and gix).
- GitHub runner labels: `macos-26` (arm64), `windows-2025`, `ubuntu-26.04`. Actions: `actions/checkout@v7`, `actions/upload-artifact@v7`, `dtolnay/rust-toolchain@1.100.1` (branch ref), `Swatinem/rust-cache@v2`, `EmbarkStudios/cargo-deny-action@v2` (cargo-deny 0.22.3).
- Tauri Linux build packages: `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`; `xvfb at-spi2-core` for headless runs. Not tested on a runner by us.
- wgpu's own CI runs GPU tests on hosted runners with Mesa lavapipe (Linux) and WARP (Windows). Software adapters are good for pass or fail only, never for timing.
- Not confirmed: that standard runners are free for this public repository.

## Crate versions

| Crate | Version | Crate | Version |
| --- | --- | --- | --- |
| wgpu | 31.0.1 | tauri | 2.13.0 |
| winit | 0.30.13 (0.31 is beta; do not use) | tauri-build | 2.8.0 |
| raw-window-handle | 0.6.2 | @tauri-apps/api, cli | 2.13.0 |
| glam | 0.34.3 | wry | 0.58.2 |
| bytemuck | 1.25.2 | tao | 0.38.0 |
| pollster | 1.0.3 | ignore | 0.4.35 |
| tree-sitter | 0.27.2 | rayon | 1.12.0 |
| tree-sitter-c | 0.24.2 | blake3 | 1.8.9 |
| tree-sitter-rust | 0.24.2 | xxhash-rust | 0.8.21 |
| tree-sitter-python | 0.25.0 | serde / serde_json | 1.0.230 / 1.0.157 |
| tree-sitter-javascript | 0.25.0 | clap | 4.6.10 |
| tree-sitter-typescript | 0.23.2 | anyhow / thiserror | 1.0.105 / 2.0.21 |
| sysinfo | 0.40.5 | criterion | 0.8.2 |

## wgpu 31 (source: gfx-rs/wgpu tag v31.0.1, CHANGELOG.md and wgpu/src/api)

- `Surface::get_current_texture()` returns a `CurrentSurfaceTexture` enum (`Success`, `Suboptimal`, `Timeout`, `Occluded`, `Outdated`, `Lost`, `Validation`). `SurfaceError` is gone.
- `InstanceDescriptor::default()` is removed: use `new_with_display_handle(...)` or `new_without_display_handle()`.
- `DepthStencilState.depth_write_enabled` and `depth_compare` are `Option`. `VertexState.buffers` is `&[Option<VertexBufferLayout>]`. `SurfaceConfiguration` has `color_space`. `DeviceDescriptor` has `default_queue`. `Queue::submit` returns `Option<SubmissionIndex>`.
- Mapped writes use `get_mapped_range_mut`; never hold a `BufferView` across `poll`, `submit` or `configure`.
- Canonical window template: `examples/standalone/02_hello_window` (winit 0.30 `ApplicationHandler`, `Arc<Window>`, `window.inner_size()` in physical pixels, `pre_present_notify()`).
- Present modes: Metal offers Fifo and Immediate only. DX12 offers Mailbox and Fifo, and Immediate only when tearing is allowed. `AutoNoVsync` falls back Immediate, Mailbox, Fifo. Record the mode actually used.
- `Features::TIMESTAMP_QUERY` exists on Metal, DX12 and Vulkan but must be checked at run time; GPU time is optional in reports. Accuracy on Apple Silicon and integrated Intel is not confirmed.
- `AdapterInfo` has `name, vendor, device, device_type, driver, driver_info, backend` and derives serde with the `serde` feature.
- Default `max_buffer_size` is 256 MiB. Reversed-Z is `Depth32Float`, `CompareFunction::Greater`, clear 0.0.
- One direct instanced draw per visible tile per shape is enough; multi-draw-indirect is not needed and is emulated on Metal.
- Not confirmed: how macOS paces a window with display sync off (ProMotion). Treat windowed frame rates on macOS with suspicion and also measure offscreen.

## tree-sitter 0.27 (source: tree-sitter tag v0.27.2, lib/binding_rust/lib.rs)

- Grammars export `LANGUAGE: LanguageFn`; use `parser.set_language(&tree_sitter_c::LANGUAGE.into())`. TypeScript exports `LANGUAGE_TYPESCRIPT` and `LANGUAGE_TSX`.
- `QueryCursor::matches` returns a `StreamingIterator`: `use tree_sitter::StreamingIterator;` and `while let Some(m) = it.next()`. A `for` loop does not compile.
- Library accepts grammar ABI 13 to 15; the five grammars above are ABI 14 or 15.
- `Parser`, `Query`, `Tree` are `Send`. Keep one `Parser` and `QueryCursor` per thread (rayon `map_init`), share `Query` by reference.
- Rust and TypeScript grammar crates export `TAGS_QUERY`. Not checked for C, Python, JavaScript.
- No published throughput figure for C was found. linux v7.3 is about 1.45 GB of C in 64,500 files, so 45 s needs about 32 MB/s across all cores.

## ignore 0.4 (source: BurntSushi/ripgrep, crates/ignore/src/walk.rs)

- `WalkBuilder::new(root).threads(n).build_parallel().run(|| Box::new(|entry| WalkState::Continue))`.
- Defaults: `hidden`, `parents`, `git_ignore`, `require_git` all true; `follow_links` false.
- `.require_git(false)` applies `.gitignore` outside a git repo, but then also reads `.gitignore` files in parent folders above the root. `.hidden(false)` is needed to see dotfiles.

## Tauri 2.13 overlay (source: tauri, wry, tao `dev` heads of early December 2026)

- **There is no official Tauri wgpu example.** wry's `examples/wgpu.rs` uses winit (not tao), wgpu 23, a small child webview, and panics on Wayland. The community `FabianLars/tauri-v2-wgpu` is from March 2024 (Tauri 2 beta, wgpu 0.19): it creates the surface from the `WebviewWindow` and renders on `RunEvent::MainEventsCleared`. Use both for ideas only.
- Tauri `Window` and `WebviewWindow` implement `HasWindowHandle` and `HasDisplayHandle`. Tauri windows are tao windows, not winit: `atlas-render` must accept any window handle and must not depend on winit.
- **macOS.** Since Tauri 2.12.1 the `macos-private-api` feature and `macOSPrivateApi` config are no-ops; transparency needs only `transparent: true` and a transparent CSS background. wry still sets a private WebKit key internally. Open issue tauri#13415: transparent in dev, white in a bundled DMG. Test a bundled build, not only `tauri dev`.
- **Windows.** wry hosts WebView2 in a child window and sets a transparent default background. wry issue 1331: the webview did not blend over wgpu until the parent window dropped `WS_CLIPCHILDREN` (`with_clip_children(false)` in winit). Whether a tao or Tauri window can do the same is not confirmed. DX12 flip-model behaviour under the child window is not confirmed.
- **Linux.** tao builds a GTK3 window and its raw handle is the top-level surface that GTK and WebKitGTK also paint into. A plain wgpu surface on that handle is not expected to work on X11 or Wayland (inference from source, no confirming issue). Likely routes: a subsurface or child X11 window under the webview, or offscreen rendering into a GTK widget under a `gtk::Overlay`. `build_as_child` is X11 only. Docked layout needs the same separate surface.
- **Multiwebview** (`Window::add_child`) is still behind Tauri's `unstable` feature. It deadlocks when called from a sync command on Windows (wry#583).
- **IPC.** `invoke` is a `fetch()` to the `ipc://` custom protocol, falling back to `postMessage`. `Channel` is Rust to JavaScript only. Sync commands run on the main thread, async ones on the async runtime. No published small-message latency figures exist; candidates that avoid `fetch` are raw `postMessage` and a local WebSocket.
- **Clocks.** WebKit (macOS, Linux) rounds `performance.now()` to 1 ms, or 20 µs when the page is cross-origin isolated. Chromium (WebView2) uses 100 µs, or 5 µs isolated. Tauri can send COOP and COEP headers through `app.security.headers`. Not confirmed: that `crossOriginIsolated` becomes true on the `tauri://` origin.
- **Self-test.** No prior art found. A surface read-back cannot see the webview; only OS window capture can (ScreenCaptureKit, Windows.Graphics.Capture or `PrintWindow`, `XGetImage`; Wayland only through a portal that prompts).
