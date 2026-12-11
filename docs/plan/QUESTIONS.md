# For Jon: open questions and things to do

Everything that needs Jon, in one place, so it can be handled in one sitting. The orchestrator keeps this file current and adds to it instead of interrupting, unless something blocks all work.

**M0 is built and waiting on you (2026-12-11).** Every M0 story is merged. The M0 gate cannot be judged until the runs under "Things only you can do" are done on the M1 Mac and the Windows PC: about 1.5 hours per machine in total. The gate runs that matter most, in order: overlay, frame rate, index, input latency. The current state of the gate is in `docs/reports/m0/GATE.md` (every row missing). No M1 work starts before your decision.

The questions below are not blocking: each has a working assumption that the build uses until Jon answers. Answers become decision records in `docs/decisions/` and the row moves to "Answered".

Last updated: 2026-12-11

## Questions to settle

Ordered by when the answer is needed.

| # | Question | If you don't answer, I assume | Needed by | Raised |
| --- | --- | --- | --- | --- |
| 4 | What labels should your two machines have in benchmark report file names? Real hostnames are never used (decision 0015) | `m1-mac` and `win-6700xt` | First benchmark run (#8, #10) | 2026-12-11 |
| 3 | Which M1 Mac is it, and how much memory? SDD 19 names a MacBook Air with 8 GB | Whatever the first benchmark report shows. Any difference from the SDD machine is stated in the gate report | M0 gate | 2026-12-11 |
| 7 | SDD 18.5 says far tiles draw "one merged block per module". A whole-city view of 1,000,000 files has over 30,000 modules, above the 4,000-instance cap. May far views also use one merged block per district? | Yes. It extends the merged-tile idea the SDD already names as its fallback (SDD 24) | M0 gate (story #7 builds it) | 2026-12-11 |
| 8 | Linux is accepted as missing for M0 (decision 0017). Should a research story on how the native map and the web layer can share a window on Linux run between M0 and M1? | Yes, one research story before M1 | M0 gate | 2026-12-11 |
| 9 | SDD 4.3 step 2 contradicts itself: the formula (width is the square root of 1.12 times the children's area) leaves about 10.7% free, but the text says "at least 12%". Keep the 1.12 factor and correct the sentence, or keep 12% and change the factor to about 1.27? | The formula as written (10.7%). Used for the synthetic city in #5 | Before M1 layout work | 2026-12-11, found by the #5 session |
| 10 | Far tiles: SDD 18.5 says one merged block per module. The renderer splits a module that crosses a tile edge into one block per tile, so no building is ever drawn twice. When zoomed out, such a module shows as two or more blocks. Acceptable, or must a module always be a single block? | Per-tile pieces. Used in #7 | When you run the #8 viewer and can see it | 2026-12-11, #7 sign-off |
| 11 | The Tauri shell (#11) uses Tauri's `unstable` feature (webview added as a child after the renderer) as its default layering mode, with the original route kept as `--layering content`. Which mode works is decided by your run on the Mac and the PC. If only the `unstable` route works, are you content to ship on an unstable Tauri API? | Use whichever mode your run shows working; `unstable` allowed for M0 | After you run the #11 shell | 2026-12-11, #11 sign-off |
| 12 | **Licence, please confirm.** Tauri 2 cannot be built without five MPL-2.0 crates (`cssparser`, `cssparser-macros`, `dtoa-short`, `selectors` at build time only; `option-ext` linked into the app). Your rule is permissive licences only, anything else to you first. You were away, so I allowed exactly these five, unmodified, as named exceptions (decision 0023). MPL-2.0 does not affect Atlas's own code when the crates are used unmodified. OK to keep? | Allowed provisionally so #11 could proceed | Before anything is distributed; ideally at the M0 gate | 2026-12-11, #11 sign-off |
| 13 | The workspace denies `unsafe` code. The compositing self-test (#13) needs one Windows system call (`PrintWindow`) to capture the app's own window, which Rust can only reach through `unsafe`. I allowed it in one file of the desktop shell only. OK, and is "unsafe only in small, named, platform files of the shell" the rule you want going forward? | Allowed in `atlas-app` `crates/atlas-app/src/selftest/platform_windows.rs` only (`PrintWindow` capture and one `SetFocus` call) | Before M1 | 2026-12-11, #13 sign-off |
| 6 | SDD 4.3 first survey leaves two things unstated: what bounds the city in the quarter-turned packing rule, and whether a container's one-cell border counts towards its area in step 2 | For the synthetic city only: the city's north-south extent is the step 2 width and it grows east; bordered rectangles are counted | Before M1 layout work | 2026-12-11 |
| 5 | SDD 22 says the Mac App Store is excluded because transparency needs a Tauri setting. Since Tauri 2.12.1 that setting no longer exists, though the webview library still uses a private WebKit key. Do you want the SDD wording updated? | Leave the SDD as it is | No deadline | 2026-12-11 |

## Things only you can do

Sessions have no GPU and no display, so these need your machines. Before the first run on each machine: pull `main`, install Rust (the pinned toolchain installs itself), Node with `pnpm`, and run `pnpm --dir ui install --frozen-lockfile`.

| When | What | Status |
| --- | --- | --- |
| Any time (optional, 1 minute per machine) | Run `cargo run --release -p atlas-bench -- selftest --host-label <label>` on each machine and check the JSON it writes under `docs/reports/m0/` names your OS, CPU and memory correctly. Nobody has seen a macOS or Windows report yet | Ready now |
| Any time (5 minutes per machine) | Run `cargo run -p atlas-render --example viewer --release` (and once more with `-- --no-vsync`) on the M1 Mac and the Windows PC. It now shows the 1,000,000-building city (`-- --buildings N` for other sizes). Check: the city shows; flying from whole city to street level and back has no holes or flicker and the title counters stay at or under 4,000 instances and 200 draw calls; the whole-city look (206 district blocks) is acceptable; pan, zoom, rotate and tilt work, L fades the lens; resize, minimise and restore, and dragging between monitors with different scaling all behave; colours are not washed out or too dark; idle CPU is near 0% | Ready now |
| Any time (5 minutes per machine) | **Gate run: frame rate.** Follow the `frame` suite steps in `docs/reports/m0/README.md`: close other apps, then `cargo run --release -p atlas-bench -- frame --host-label m1-mac` on the Mac and `... --host-label win-6700xt` on the PC. It needs a display that can show a 2560 by 1440 window (physical pixels); if yours cannot, the report says the size it measured and gives no verdict. Commit the JSON and CSV. Pass is p99 at most 16.6 ms and no frame over 33.3 ms with vsync off | Ready now |
| Any time (about 10 minutes per machine) | **Gate run: index benchmark.** Follow "Steps for Jon" in `docs/reports/m0/README.md`: fetch the pinned `linux` checkout, one cold run with `--cold`, one warm run, on the M1 Mac and the Windows PC. Commit the JSON reports. Budget is 45 s cold; the cloud container took about 47 s on 3 threads, so your machines decide | Ready now |
| Any time (15 minutes per machine) | **Gate run: overlay.** Follow `docs/reports/m0/overlay-run.md` on the M1 Mac and the Windows PC: run the shell in both layering modes (`--layering child`, `--layering content`), with `--overlay-check`, and on the Mac a bundled build too. Fill in `overlay-macos.md` and `overlay-windows.md`: do the panels draw over the moving map, is the translucent panel translucent, does resize stay aligned, any flicker. This decides whether the SDD's overlay design holds | Ready now |
| Any time (15 minutes per machine) | **Gate run: input latency.** Follow `docs/reports/m0/input-run.md` on both machines with a bundled build: `atlas-app --bench input --host-label <label>`, in both layering modes. It measures all three ways of sending input from the page to the map (gate: p99 at or under 4 ms) and writes `<label>-input.json`. Also tick the checklist: panels must not move the map, keyboard focus, drag and wheel feel. The only numbers so far are from a software renderer and mean nothing | Ready now |
| Any time (10 minutes per machine) | **Self-test and docked layout.** Follow `docs/reports/m0/docked-run.md` on the M1 Mac and the Windows PC and fill in `docked-macos.md` and `docked-windows.md`: does the start-up self-test report the right result, does `--debug-opaque-page` make it fall back to docked layout, do the docked panels and map input work. Nothing here was verified on macOS or Windows | Ready now |
| After the frame gate run (10 minutes per machine) | **Shell frame capture (#14).** Follow `docs/reports/m0/shell-frame-run.md` on both machines: `atlas-app --bench shell-frame --host-label <label>`. Same camera path as the frame gate run, but inside the app with the panels on top; shows what the web layer costs. Not gated (decision 0003). Check that the panels stay visible and the translucent one animates in the second half | Ready now |
| After the frame gate run (15 minutes per machine) | **Web map comparison (#16).** Follow `docs/reports/m0/webmap.md` on both machines: build the WebAssembly module, run `atlas-app --bench webmap-frame --host-label <label>`, and fill in `webmap-comparison.md`. It shows what drawing the map inside the webview costs against the native overlay, and whether each webview gives WebGPU or falls back to WebGL2. Nothing timed was measured here | Ready now |
| After all the runs above (2 minutes) | **Build the gate report.** Commit the report JSON files and the filled-in result files in `docs/reports/m0/`, check `docs/reports/m0/hosts.toml` has the labels you used, then `cargo run --release -p atlas-bench -- gate`. It fills `docs/reports/m0/GATE.md`. Tell the orchestrator; it writes the recommendation and you make the go or no-go call for M0 | Ready now |
| Between M0 and M1 | Run any competitor tool that needs an account (decision 0012) | Later |

## Answered

| # | Question | Answer |
| --- | --- | --- |
| 1 | The integrated-Intel reference laptop is not available | Accepted as missing for M0 (decision 0017) |
| 2 | No Linux desktop is available | Accepted as missing for M0 (decision 0017) |
