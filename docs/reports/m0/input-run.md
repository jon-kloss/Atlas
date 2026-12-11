# Running the input check (#12)

Story #12: pointer, wheel and key events that land on the web layer reach the Rust renderer and move the camera. The delay is measured against the 4 ms budget (SDD 18.8 and 19, decision 0006). Results go into `<label>-input.json` in this folder.

Set the machine up as in [`overlay-run.md`](overlay-run.md) ("Once per machine").

## 1. The controls (both layering modes)

Dev build, two terminals, from the repository root. In the first:

```
pnpm --dir ui dev
```

In the second, child layering:

```
cargo run -p atlas-app -- --overlay-check
```

then content layering:

```
cargo run -p atlas-app -- --overlay-check --layering content
```

The camera orbits until the first input that moves it, then input controls it. Forwarding from the web layer applies in overlay layout. In docked layout (#13) the map takes native input and the budget does not apply (decision 0009); add `--layout overlay` to force overlay if the self-test chose docked. Each start prints `atlas input: transport=invoke cross_origin_isolated=... timer_step_ms=...`.

| Input | Expected |
| --- | --- |
| Drag with the left button | the ground under the pointer follows it |
| Wheel | zooms in (up) and out (down) about the pointer |
| Right-drag | rotates |
| Shift + right-drag | tilts |
| Middle click, or Home | fits the whole city |
| Arrows, or W A S D | move |
| `+` and `-` | zoom about the centre |
| Q and E | rotate |
| R and F | tilt up and down |
| Click, drag or scroll **on a panel** | the map does **not** move |
| Hold an arrow key | the map keeps moving while it repeats, and stops on release |
| Click a panel, then press an arrow | the map still moves (keys are not tied to the surface) |

Also try the other two transports, one at a time:

```
cargo run -p atlas-app -- --transport post-message
```

```
cargo run -p atlas-app -- --transport websocket
```

## 2. The measurement

Use a bundled (release) build: a dev build is unoptimised and loads the page from Vite.

macOS:

```
pnpm --dir ui tauri build --bundles app
```

Windows:

```
pnpm --dir ui tauri build --bundles nsis
```

Build the WebAssembly module (`pnpm --dir ui webmap:wasm`, see [`webmap.md`](webmap.md)) **before** the bundle if the web map will also be run, and rebuild the bundle after any change to `ui/`: a bundle embeds `ui/dist` as it was at build time, and `target/release/atlas-app` is replaced by whichever of `cargo run --release` and `pnpm --dir ui tauri build` ran last (a `cargo run --release` build needs the dev server and is not the bundled build).

Then, from the repository root, so the report lands in `docs/reports/m0`:

macOS:

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --bench input --host-label m1-mac
```

Windows (PowerShell):

```
target\release\atlas-app.exe --bench input --host-label win-6700xt
```

Bench mode forces overlay layout (decision 0009), and `--layout docked` is refused with it. Run the layering mode that composites on that machine (known from the overlay run in [`overlay-run.md`](overlay-run.md); default `child`, add `--layering content` if only content mode composites). The report is always `<label>-input.json`, so a second run in the other mode overwrites the first. To keep both, use a second host label for the other mode (for example `m1-mac-content`) and add it to `hosts.toml`; the gate fills the macOS or Windows input row from the **newest** report of that system, so a second label listed in `hosts.toml` can replace the compositing-mode report in the gate row if it is newer. Run the mode that composites last, or leave the extra label out of `hosts.toml` (it is then listed as ignored and fills no row). The run takes about 3 minutes and closes the window when it is done:

1. It builds the 1,000,000-building city (a few seconds). The window must be visible and in front the whole time.
2. For each transport in turn (`invoke`, then `post-message`, then `websocket`) a panel at the bottom asks for **20 seconds of real input**: move the mouse, drag with each button, scroll, and press the arrows, W A S D, + -, Q E and R F. Keep the pointer over the map, not over a panel.
3. Then comes a **synthetic burst**, 10,000 pointer moves, 10,000 wheel steps and 10,000 key events dispatched from JavaScript at 1,000 per second (about 30 seconds). Hands off. The map shakes left and right a little.
4. The page reloads for the next transport.

The terminal prints one line per measurement, then `wrote .../<label>-input.json`. Paste the printed lines into the pull request or report.

Options: `--real-secs N` (0 skips the real-input part), `--synthetic N` per kind (fewer than 10,000 gives no verdict), `--buildings N`, `--out DIR`. Diagnostic options (#50; any of them makes the run a diagnostic run, written as `<label>-input-<options>.json` with the options as `nosurf`, `no-vsync`, `r<N>` and `nocatchup`, and ignored by the gate; see "Finding the cause" below): `--no-surface-thread` (the swap-chain thread is the default), `--input-present-mode no-vsync` (default `vsync`), `--synthetic-rate N` (events per second, default 1000), `--no-catch-up` (a late generator tick sends one event and drops the overdue ones, counted in `generator_dropped`, instead of sending them all at once).

## What the report holds

- `latency.<transport>.<source>.<kind>`: p99 in ms, with p50, p95, max and mean in `stats`, from the moment the JavaScript handler starts to the moment the event is in the renderer's input queue on the main thread. `source` is `real` or `synthetic`; `kind` is `pointer`, `wheel` or `key`.
- **Verdict** (only with at least 10,000 events of that kind): `pass` if p99 + error ≤ 4 ms, `fail` if p99 − error > 4 ms, otherwise `inconclusive`. Real input rarely reaches 10,000 events, so it is reported without a verdict.
- `error.<transport>`: the error bound, = the largest half round trip of the clock-offset estimates + 2 × the page's timer step + any unexplained drift between offset windows. The page and Rust run different clocks in different processes; the offset is estimated from round trips every second (the fastest per 5-second window, as NTP does).
- `timer_step.<transport>`: the smallest `performance.now()` step the page saw. WebKit (macOS) gives 1 ms unless the page is cross-origin isolated (then 0.02 ms); WebView2 gives 0.1 ms (0.005 ms isolated). The shell asks for isolation (COOP and COEP headers); `params.transports.<t>.cross_origin_isolated` says whether it worked.
- `rtt_half.<transport>.<source>.<kind>`: half the page-measured round trip, one clock only, given without a verdict. For `invoke` and `post-message` the reply leaves after the main thread enqueued the event, so it is an upper-bound estimate. For `websocket` the reader thread replies before the main thread picks the event up, so it leaves that hop out and is **not** an upper bound.
- `lost.<transport>.<source>.<kind>`: events the page sent that Rust did not log. Must be 0.
- `main_thread_share.<transport>` and `params.transports.<t>.end_point`: whether the transport handler itself ran on the main thread (end point = enqueue on arrival) or the main thread picked the event up from another thread (WebSocket).
- `params.transports.<t>.paths`: how the records actually arrived, counted in Rust: `fetch`, `post-message` or `websocket`. For `invoke` it must be all `fetch`, for `post-message` all `post-message`.
- `params.frames_drawn` and `run_secs`: the scene was rendering throughout.

- **Diagnostics (#50), no verdicts.** `main_loop.<t>.<phase>`: main-thread time per pass of the render loop (`select`, `acquire` = getting the surface texture, where a vsync-paced loop waits for the display, `encode` = encode and submit, `present`, `busy` = the whole pass, `between` = from one pass's end to the next's start). `frame_interval.<t>` and `refresh_hz_estimate.<t>` (1000 / p50 interval; the display rate only while `acquire_wait_share.<t>` is near 1). `frame_overlap.<t>.<source>`: per event, how much of its measured span the main thread spent inside a pass; `acquire_overlap` the part inside acquire; `outside_frame` the rest. `process_wait.websocket.<source>`: reader thread to main-thread enqueue. `params.present_mode` is the surface's present mode (`Fifo` = vsync) and `params.input_present_mode` the option given. For the IPC transports the moment an event reaches the process cannot be observed (the first Rust code to see it already runs on the main thread), so only the overlap with passes is given.

## Finding the cause of a failed input row (#50)

Two runs of the same bundled build, one after the other, window in front, hands off during the synthetic bursts (`--real-secs 0` skips the real-input part):

macOS, from the repository root. First run:

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --bench input --host-label m1-mac --real-secs 0
```

Second run:

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --bench input --host-label m1-mac --real-secs 0 --input-present-mode no-vsync
```

The first is a normal gate run (`m1-mac-input.json`). The second presents without waiting for the display (`Immediate`). It is a **diagnostic run**: the report says so in its first note and in `params.diagnostic`, it is written as `m1-mac-input-no-vsync.json` so it never replaces the gate run, and `atlas-bench gate` lists it under "Reports ignored" and never uses it for a row. Do not commit a diagnostic report as a gate result.

How to read the pair, transport `invoke`:

| What the runs show | Means |
| --- | --- |
| vsync run: `main_loop.invoke.acquire` p50 close to one refresh (8.3 ms at 120 Hz), `acquire_wait_share` near 1, `frame_overlap.invoke.synthetic` close to the latency at p50 and p99; no-vsync run: latency p99 falls to about the pass's CPU time (around 1 ms) | The main thread waits for the display inside acquire and forwarded events wait for it; the swap-chain thread (the default) removes that wait |
| vsync run: the wait is in `present` or `encode` instead of `acquire` | Same cause, a different phase; tell the orchestrator which |
| `frame_overlap` small against the latency, `outside_frame` large, and the no-vsync run no better | The main thread is not the cause; the delay is in the webview or the IPC path. Report it; the fix above would not help |
| `restarts.<t>` above zero | The window was hidden or covered during a measurement; that attempt was discarded and the transport measured again (older reports: many `frames_skipped.<t>.occluded` or `page_hidden_ms.<t>` above zero, which the current bench no longer keeps) |

### The swap-chain thread (default since decision 0025)

A thread of its own gets the next surface texture and presents it; the main thread, which receives the forwarded input, never waits for the display. It still selects, encodes and submits every frame, and all window and webview work stays on it. The shell and the input bench use it by default, and a default input bench run is the gate run (`<label>-input.json`, empty `params.diagnostic`; `params.surface_thread` is `on`). The run prints `atlas-app: surface thread on` at start. In the report, `main_loop.<t>.acquire` is near zero and the display wait shows in `surface_acquire.<t>`.

`--no-surface-thread` keeps acquire and present on the main thread, for diagnosis only: a bench run with it is a diagnostic run (`<label>-input-nosurf.json`), which the gate ignores. `--surface-thread`, the default, is still accepted and changes nothing.

Where the thread is used: the interactive shell in overlay and docked layout, and `--bench input`. Not used: the start-up self-test (it draws a few solid frames with the renderer's own acquire and present and captures the window before the layout is decided; the thread is started with the shell but stays idle until the self-test is over), `--bench shell-frame` (it drives its own frames without vsync and times them on the main thread), the web map (`--webmap`, `--bench webmap-frame`: no native surface), the renderer viewer and `atlas-bench frame` (they draw with the renderer's own acquire and present, unchanged).

### Next Mac visit: one clean gate run and the hand checklist

The bench brings its window to the front when each transport's page loads and does not start measuring a transport until the window has drawn several frames in a row without being covered and the page reports itself visible. If that does not happen within 20 seconds it stops with exit code 1 and writes no report (the terminal says `the window and page were not visible`): bring the Atlas window to the front and run again.

Click the Atlas window once at the start, then keep your hands fully off the mouse, trackpad and keyboard until the window closes: do not switch to another app or Space, do not cover the window, do not touch the terminal. Any input you give is recorded as extra "real" events. If the window is hidden or covered during a transport's measurement, that measurement is thrown away and the transport is measured again once the window is back in front (the page says so); after three disturbed attempts the bench stops with exit code 1 and no report (`the window was hidden or covered during each of 3 attempts`). The report counts the discarded attempts in `restarts.<transport>`.

Build the bundle (from the repository root):

```
pnpm --dir ui install --frozen-lockfile
```

```
pnpm --dir ui tauri build --bundles app
```

The gate run (writes `m1-mac-input.json`, about 2 minutes, hands off; `--real-secs 0` skips the real-input part as in the earlier runs):

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --bench input --host-label m1-mac --real-secs 0
```

It prints one line per measurement and `wrote .../m1-mac-input.json`. Check the report's notes: no `WARNING` (window not in front, or `WARNING surface thread`: the thread did not run throughout) and no `DIAGNOSTIC RUN` note, and `params.surface_thread` is `on`. With the thread, the Mac measured `invoke` p99 2.46 ms against an error bound of about 2.6 ms: the verdict reads INCONCLUSIVE, which decision 0025 accepts for M0 when p99 is under 4 ms.

Then by hand, in the interactive shell (the thread is on by default):

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --overlay-check
```

- drag a window edge to resize, several times;
- minimise and restore;
- cover the window with another and uncover it;
- move it to another display and back, if one is attached;
- close it while the camera moves.

The map must keep drawing after each step, never freeze, and the app must close cleanly (no crash report, the terminal returns). Watch the terminal for AppKit warnings: the swap-chain thread reads the window's occlusion state through wgpu, an AppKit call off the main thread.

### Earlier diagnostic runs

The diagnostic options stay for a later investigation: `--no-surface-thread`, `--input-present-mode no-vsync`, `--synthetic-rate N` and `--no-catch-up`. Each makes the run a diagnostic run with its own file name, which the gate ignores. Decision 0025 keeps the synthetic rate and pacing as they are.

The error bound (`error.<t>`) stays about 2.5 to 3.4 ms while the page timer step is 1 ms (WebKit without cross-origin isolation, which a page loaded through Tauri's custom scheme cannot get), so on macOS a p99 below about 0.6 ms would be needed for a pass verdict.

## Transports

| Transport | How | Security surface |
| --- | --- | --- |
| `invoke` (default) | Tauri IPC: `fetch` to the `ipc:` protocol with the raw 40-byte record | Tauri's IPC only |
| `post-message` | the same IPC after Tauri falls back to `window.ipc.postMessage` (the page fails one `ipc:` fetch to trigger Tauri's own fallback; Tauri 2.13 has no public handler for raw postMessage) | Tauri's IPC only |
| `websocket` (opt-in) | a WebSocket to `127.0.0.1` on a random port; the per-launch token is checked at the handshake; `connect-src` gets `ws://127.0.0.1:<port>` at run time only when this transport is in use | a local listener |

The default stays `invoke` until numbers from both machines exist. Moving the default to `websocket` needs Jon's sign-off (SDD 20).

## Not verified in the cloud container

The container has no display and no GPU, and the Linux overlay does not composite ([`overlay-linux.md`](overlay-linux.md)). There, under Xvfb with llvmpipe, the following ran: the whole bench in both layering modes, and real X input sent with `xdotool` (drag, right-drag, wheel and keys). The input moved the camera, as screenshots of the map showed, and every transport delivered on the path it claims. Not verified there: any timing that means anything, cross-origin isolation on macOS and Windows, focus behaviour, and everything visual on macOS and Windows.
