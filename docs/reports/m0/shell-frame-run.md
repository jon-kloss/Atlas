# Shell frame capture: run steps (#14)

Not verified by the session that wrote it: the session had no GPU, display, macOS or Windows machine. It ran the capture only on Linux under Xvfb with a software Vulkan adapter, which proves the harness runs and nothing about speed.

## Run

Do this after the bare run of `frame` (#8) on the same machine, under the same conditions: plug in power, close other apps, turn off Low Power Mode on the Mac, use a Balanced or High performance plan on Windows. Do not touch the mouse or move, cover or minimise the window during the run.

1. `git pull`, then `pnpm --dir ui install --frozen-lockfile`.
2. Start the web layer's dev server in a **second terminal** and leave it running for the whole run: `pnpm --dir ui dev`. (`cargo run --release -p atlas-app` is built without Tauri's `custom-protocol` feature, so it loads the page from this server, not from `ui/dist`. Without the server the run fails after 30 seconds.)
3. In the first terminal, from the repository root, run, then leave the machine alone (about 5 to 10 minutes: city generation, then four passes of 3,600 frames):
   - macOS: `cargo run --release -p atlas-app -- --bench shell-frame --host-label m1-mac`
   - Windows: `cargo run --release -p atlas-app -- --bench shell-frame --host-label win-6700xt`

   Alternative with no dev server: build the bundle with `pnpm --dir ui tauri build --bundles app` (macOS) or `--bundles nsis` (Windows) and run the bundled executable (paths in [`input-run.md`](input-run.md), section 2) with the same `--bench shell-frame ...` options.
4. If it is not known yet which layering works on the machine, run it again with `--layering content` and `--host-label m1-mac-content` (or `win-6700xt-content`) and say which one showed the panels. Add the extra label to `hosts.toml` if it should appear in the gate report.
5. The files land in `docs/reports/m0/`: `<label>-shell-frame.json` and `<label>-shell-frame-times.csv`. Commit both to a branch named `reports/<label>-shell-frame` and push, or attach them to issue #15.

## Checklist while it runs

- [ ] A window opens with the moving city and, over it, the translucent panel (left), the opaque panel (right) and the line of text. They are visible for the whole run.
- [ ] After roughly half the run (the idle passes end) the translucent panel starts to grow and shrink continuously, with a glow. If it never moves, the busy run did not run with an animation: say so.
- [ ] The window did not need to be resized by hand. If the display cannot give 2560 by 1440 physical pixels, the report says what size it measured.
- [ ] The process exits by itself and prints the measurements and two `wrote` lines.

## Checklist for the report

- [ ] `gpu.name` is the real GPU, `device_type` is not `Cpu`, `software_adapter` is false.
- [ ] `gpu.present_mode` is not `Fifo` or `FifoRelaxed`. If it is, vsync was on and the numbers are display-paced.
- [ ] `gpu.surface_width` and `surface_height` are 2560 and 1440.
- [ ] `params.path_hash` equals the one in `<label>-frame.json` from the bare run.
- [ ] `params.webview_kind` and `params.webview_version` name the system web view.
- [ ] Every frame-time measurement says `no_budget`.
- [ ] Compare `frame_ms.shell` with `frame_ms.window` (bare), and `frame_ms.shell.busy_ui` with `frame_ms.shell`. A plateau near the display refresh rate in the CSV is likely compositor pacing, not renderer cost; the report notes say so. A large gap to the bare numbers is a finding for the gate report (#15), not something to fix here.

## Known limits

- The Linux overlay does not work (see `overlay-linux.md`), so Linux numbers say nothing about the overlay.
- The page cannot report that its animation is running (no IPC by design); the busy run is confirmed by looking at the window.
- `--layout docked` is refused: only the overlay layout is measured here.
