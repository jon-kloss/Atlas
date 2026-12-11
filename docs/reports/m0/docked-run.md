# Running the compositing self-test and docked layout (#13)

How to run the shell's start-up layout decision and the docked layout, and what to look at. Results go into `docked-macos.md` and `docked-windows.md` in this folder. Linux is out of scope for #13; what was seen in a cloud container is in `docked-linux.md`.

Set-up and build steps are the same as for the overlay check: see `overlay-run.md` ("Once per machine", "Dev build", "Bundled build").

## What the shell does at start-up

1. **Layout setting.** `--layout auto|overlay|docked`, or the environment variable `ATLAS_LAYOUT` with the same values. The flag wins. Default `auto`.
2. **Forced** (`overlay` or `docked`): no self-test. The layout is applied straight away.
3. **Automatic**: the self-test runs if this system can capture the window without asking the user anything:
   - **Windows**: always. `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)` copies the window's client area as the desktop window manager composed it. No permission, no prompt.
   - **macOS**: only if Atlas already has the Screen Recording permission (checked with `CGPreflightScreenCaptureAccess`, which never prompts). Then `CGWindowListCreateImage` captures Atlas's own window. Without the permission there is no test and the layout is *assumed*.
   - **Linux**: no capture method; the layout is assumed (docked, because the overlay is known not to work there).
4. **The test itself.** The map is drawn as one solid green (`#20C060`) and the page shows one magenta (`#FF00FF`) 64 by 64 CSS-pixel square in the middle of an otherwise transparent page. After the page reports it has loaded and at least two green frames were presented, the window is captured at 100, 250, 500 and 1000 ms after page load until a capture reads clearly. Two points are read (the median of a 5 by 5 block each):
   - the middle of the square: magenta if the web layer is on top;
   - a quarter of the width to the right: green if the page is really transparent.
   | Under the square | Beside it | Result |
   | --- | --- | --- |
   | magenta | green | **passed**: overlay layout |
   | magenta | white or another colour | **failed** (webview opaque): docked layout |
   | magenta | black | try again; after the last try **inconclusive** (an opaque black page, or a capture that does not include the GPU layer) |
   | green | green | try again (the webview may not have painted yet); after the last try **failed** (web layer not on top): docked layout |
   | green | anything else | **failed** (web layer not on top): docked layout |
   | the same colour twice, neither green nor magenta | | blank, try again; after the last try **inconclusive** |
   The test gives up as **inconclusive** 5 s after it started without a readable capture (page not loaded, window minimised or hidden so no frame is presented). Inconclusive or unavailable means **assumed**: overlay on macOS and Windows when the window and page are configured transparent, docked otherwise.
5. **Log.** Every start prints one line, for example
   `atlas layout: docked (reason=self-test-failed: the webview is opaque: white beside the patch instead of the map)`.
   When the test ran, one more line before it gives the method, the number of captures, the time spent capturing, and when the test finished after page load and after start.
6. **Docked layout.** The full-window webview is hidden and two opaque webviews are added: the tool rail on the left (72 px) and the inspector on the right (420 px, SDD 17.1). The map is drawn between them and takes pointer and keyboard input directly from the window (decision 0009). When docked layout was not forced, the inspector shows a one-time "Transparent layer not available" notice with the reason (SDD 17.3); it is dismissed with its button and comes back at the next start (no settings file in M0).

## Runs (each with `--layering child` and `--layering content`)

From the repository root, after `pnpm --dir ui dev` in another terminal (dev build), or with the bundled executable and the same options:

```
cargo run -p atlas-app -- --overlay-check --layering child
cargo run -p atlas-app -- --overlay-check --layering child --layout overlay
cargo run -p atlas-app -- --overlay-check --layering child --layout docked
cargo run -p atlas-app -- --overlay-check --layering child --debug-opaque-page
```

Then the same four with `--layering content`. `--overlay-check` adds the facts line, the time of the first frame, and one line per capture.

macOS only, to learn whether capturing Atlas's own window works without the permission (this **may show the Screen Recording prompt**; answer "Deny" to keep the system as it was, or allow it to see the self-test run at every later start):

```
cargo run -p atlas-app -- --overlay-check --self-test-capture
```

`--debug-opaque-page` paints the page white. Expected: the self-test fails ("webview is opaque") and docked layout is chosen with the notice; on macOS without the permission it is assumed docked ("page was made opaque").

## What to look for

1. **Start-up log.** Paste the `atlas layout:` line, and the `atlas self-test:` lines when the test ran.
2. **Start-up flash** (automatic runs where the test runs): the map shows solid green with a small magenta square for a moment after the window appears. Note how long it seems and whether it is acceptable.
3. **Overlay layout**: exactly as in `overlay-run.md` (panels over the moving city).
4. **Docked layout**:
   - the rail on the left and the inspector on the right are opaque Night-blue panels; the city shows only between them, never through or over them;
   - the city starts framed in the middle of that area and turns slowly;
   - **mouse over the map**: drag moves the map, the wheel (or two-finger scroll) zooms towards the pointer, right-drag rotates, Shift + right-drag tilts, middle-click frames everything again; the first of these stops the slow turn;
   - **keyboard** (click the map first): arrows or W A S D move, + and - zoom, Q and E rotate, R and F tilt, Home frames everything;
   - click into the inspector, then back on the map: do the keys reach the map again?
   - mouse over the panels does not move the map;
   - **resize** (edges, corner, maximise, restore): the panels keep their widths and stay at the edges, the map area follows, nothing overlaps;
   - the notice appears for automatic docked starts and not for `--layout docked`.
5. **Timing**: the `first frame presented` line, and for test runs `done_after_page_load` and `done_after_start`.
