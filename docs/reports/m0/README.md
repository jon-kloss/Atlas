# M0 benchmark reports

One JSON file per suite per machine, produced by `atlas-bench` (decision 0015).

## Before the first run

Once per machine, from [Tauri 2's prerequisites page](https://v2.tauri.app/start/prerequisites/) (read from its source in `tauri-apps/tauri-docs`, branch `v2`, on 2026-12-11) and this repository:

- git, and Rust through rustup. The toolchain in `rust-toolchain.toml` installs itself. On Windows pick the MSVC host triple (`x86_64-pc-windows-msvc`) in the rustup dialog, or run `rustup default stable-msvc` if Rust is already installed.
- Node.js (the LTS release; CI uses 22) and pnpm 10.28.0 (`corepack enable`, or install pnpm directly), then `pnpm --dir ui install --frozen-lockfile` from the repository root. Only the shell and web map runs need these; `atlas-bench frame` and `index` do not.
- macOS: the Xcode Command Line Tools (`xcode-select --install`); Tauri's page says they are enough when only desktop apps are built, full Xcode otherwise. The page lists macOS 10.15 as its minimum, not stricter than the SDD's.
- Windows: the Microsoft C++ Build Tools with the "Desktop development with C++" workload, and the WebView2 runtime. WebView2 is already installed on Windows 10 from version 1803 and on later versions. Not confirmed by that page: whether a full Visual Studio install can stand in for the Build Tools.
- Not confirmed: minimum Xcode version, minimum Rust version.

## Run

```
cargo run --release -p atlas-bench -- <suite> --host-label <label> [--out <dir>]
```

- `<suite>` is a registered suite: `selftest` proves the harness works; `frame` and `index` are M0 gate suites run by `atlas-bench`. `input` (a gate row), `shell-frame` and `webmap-frame` are not `atlas-bench` suites: they run inside the shell (`atlas-app --bench ...`), see below.
- `--host-label` is required: 1 to 32 characters from `a-z`, `0-9` and `-`. Pick a label for the machine, such as `m1-mac` or `win-6700xt`. **Never the real hostname.**
- `--out` defaults to this folder (`docs/reports/m0`) when run inside the workspace, otherwise the current folder.

## File names

`<host-label>-<suite>.json`, for example `m1-mac-frame.json`. Running the same suite on the same label overwrites the file.

## Contents

The schema lives in `crates/atlas-bench/src/report.rs` (`schema_version` 2; version 1 files still read, with no error bounds): commit, suite, host label, start time (UTC), OS, CPU, cores and memory, optional GPU and surface facts, suite parameters, measurements (value, unit, optional budget, optional statistics, verdict, optional error bound) and notes. Percentiles use the nearest-rank method. Verdicts are `pass`, `fail`, `no_budget` and, since version 2, `inconclusive`: a value whose error bound straddles the limit (#12).

## Exit code

`0` whenever the suite ran and the file was written, even if a measurement is `fail` (CI never gates on timing in M0, decision 0011). Check the printed `PASS`/`FAIL` lines or the `verdict` fields before committing a report. The commit hash comes from the build; a dirty working tree is not flagged.

## Rule

Reports contain **no hostname, user name or path under a home folder**. Read a report before committing it. Timings from CI (`ci-selftest.json`, uploaded as a workflow artifact) are smoke tests and are never gate numbers (decision 0011).

## `index` suite (M0 gate: parse a 100,000-file repository)

Walks, hashes, parses with tree-sitter and runs one symbol query per parsed file (decision 0005). Pass: `index_total_s` under 45 s, cold, on each reference machine. The 45 s budget is applied **only** when the repository is a checkout root at the pinned `linux` commit; any other repository gets no verdict. `budget_share` is the total divided by 45, so later stages can see how much room is left.

### Steps for Jon

1. Fetch the pinned repository outside the repo (story #4):
   `cargo run --release -p atlas-testrepos -- fetch linux`
   It prints the folder (default: the OS cache folder, or `$ATLAS_TEST_REPOS`). On macOS and Windows some file names collide by case; the walk then sees a few files fewer than the 96,076 seen on Linux.
2. **Cold run.** Empty the file cache first, then run once with `--cold`:
   - macOS: `sudo purge`
   - Windows: reboot, then run before opening anything else. Run the already built `target\release\atlas-bench.exe` (from `cargo build --release -p atlas-bench` before the reboot) instead of `cargo run`, so nothing rebuilds and warms the cache: `target\release\atlas-bench.exe index --host-label <label> --repo <path-to-linux> --cold`.
   - Linux: `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches`

   `cargo run --release -p atlas-bench -- index --host-label <label> --repo <path-to-linux> --cold`
   writes `<label>-index-cold.json`.
3. **Warm run** straight after, without `--cold`: writes `<label>-index-warm.json`.
4. **Scaling:** `... --threads 1 --run-id warm-1t` writes `<label>-index-warm-1t.json`.

`--cold` is a declaration. The harness cannot check the cache state. `--run-id` sets the part after the suite name (default `cold` or `warm`); the same id overwrites the file. Default threads: cores minus one (SDD 18.6).

### What is in the report

Parameters: the repository folder's base name only, its `git rev-parse HEAD`, thread count, cold flag, run id, file and byte counts. Measurements: `index_total_s`, `walk_hash_s`, `parse_s`, `budget_share`, `files` (walk entries: includes symlinks and unreadable files), `files_parsed`, `files_skipped` (no grammar in M0: C++ and other languages; over 2 MB; symlinks), `bytes`, `bytes_parsed`, `symbols`, `mb_per_s` (parsed bytes over `parse_s`), `files_with_errors` (the tree has error nodes; the file still yields the symbols that parsed), `parse_timeouts` (5 s per file limit), `read_errors`, `walk_errors`. No file content, file name or full path is written.

## `frame` suite (M0 gate: 1,000,000 buildings at 60 frames per second)

Flies the scripted camera path (`crates/atlas-scene/src/camera_path.rs`) over the synthetic city through tile selection and the bare renderer (decision 0003): whole city, down to one district, module level, street level, a low pass across several districts, a full turn at mid height, and back out. A pose is a pure function of the frame index, so every machine renders the same 3,600 frames; the report's `path_hash` proves it. Each mode flies the path once as warm-up and measures the second pass.

```
cargo run --release -p atlas-bench -- frame --host-label <label> [--buildings 1000000] [--seed S] [--size 2560x1440] [--mode window|offscreen|both] [--frames 3600]
```

Defaults are the gate run: 1,000,000 buildings, the generator's default seed, 2560 by 1440 physical pixels, both modes, 3,600 frames.

- **Window** (the gate number): a window whose inner size must be exactly `--size` in physical pixels, with vsync off where the system allows it. If the decorated window cannot get the size, a borderless one is tried and noted; if that fails too, the run is measured at the surface size it really got, the report states that size and gives no gate verdict. The size is the configured surface in physical pixels, never the logical window size (decision 0002). The run is abandoned with a note if the window is resized, minimised, covered or closed. Frame time is wall clock from the start of selection for one frame to the start for the next.
- **Offscreen** (cross-check): renders to a texture and waits for the GPU every frame, so no compositor can pace it. Where the adapter offers timestamp queries, `gpu_pass_ms` records the map pass on the GPU (informational; accuracy on Apple Silicon is not confirmed).

Pass (decision 0002): `frame_ms.window` (the 99th percentile) at most 16.6 ms **and** `frame_ms.window.max` at most 33.3 ms. These two verdicts are given only under gate conditions: 1,000,000 buildings, 3,600 frames, a verified 2560 by 1440 surface and a hardware adapter. Otherwise they say `no_budget` and a note gives the reason. **If the present mode is `Fifo`, vsync was on: the run is not valid and both are `fail`, never `pass`.** `instances.max` (4,000, decision 0004) and `draw_calls.max` (200) are checked on every run.

Files: `<label>-frame.json` and `<label>-frame-times.csv` (one row per frame: window, offscreen and GPU times, selection time, instances, draw calls). The report names the adapter, backend, driver, the present mode in force, the verified surface size and whether the adapter is a software one (`params.software_adapter`; a software adapter never gets a gate verdict). Since #106 `scene_build_s` (here, in `shell-frame` and `scene_build_ms` in `webmap-frame`) times the scene worker's build: tile tree, scene data and the four staged encodes of every array. Earlier reports timed the tile tree and scene data only, so do not compare that field across the change.

### Steps for Jon

Do this on the M1 Mac (label `m1-mac`) and the Windows desktop (label `win-6700xt`). Each run takes a few minutes.

1. Plug in power. Close other apps, browsers included. On the Mac, turn off Low Power Mode. On Windows, use the Balanced or High performance power plan.
2. Update `main` and build once: `git pull`, then `cargo build --release -p atlas-bench`.
3. Run, then leave the machine alone: do not move, cover or minimise the window that opens (that aborts the windowed run) and do not touch the mouse.
   - macOS: `cargo run --release -p atlas-bench -- frame --host-label m1-mac`
   - Windows: `cargo run --release -p atlas-bench -- frame --host-label win-6700xt`
4. Check the printed lines. `frame_ms.window` and `frame_ms.window.max` say `PASS` or `FAIL`. If they say `----`, or the notes say "NOT VALID" or "Windowed run not measured", the run did not count: read the notes in the JSON for the reason.
5. The files land in `docs/reports/m0/`: `<label>-frame.json` and `<label>-frame-times.csv`. Read the JSON: it must name your GPU and show `"present_mode"` other than `Fifo` and `"surface_width": 2560, "surface_height": 1440`.
6. Send them: commit both files to a branch named `reports/<label>-frame` and push, or attach them to issue #15.

If the window cannot be 2560 by 1440 on this display, the report says so, gives the surface size actually measured and no gate verdict. In that case use a display of at least 2560 by 1440 physical pixels, or lower the display's scaling so the window fits; `--size WxH` measures another size for comparison only and never gives a gate verdict. On a 2560 by 1600 MacBook Air panel at the default scaling a 2560 by 1440 physical window is 1280 by 720 points and fits. A display that can only give `Fifo` makes the windowed run not valid; the offscreen numbers are still in the report.

## `shell-frame` (not gated: the frame path inside the shell, story #14)

Flies the same scripted path as `frame` inside the Tauri shell with the transparent web layer on top, to show what the overlay costs beside the bare-renderer numbers (decision 0003: the gate number is the bare renderer; **no budget and no pass/fail verdict** is attached to any shell frame time). Two runs, each a warm-up pass then a measured pass: the web layer idle (the sample panels of #11 showing), then one panel animating continuously with a CSS animation (`frame_ms.shell.busy_ui`), which tests the SDD 18.8 claim that interface work cannot slow the map.

```
cargo run --release -p atlas-app -- --bench shell-frame --host-label <label> [--buildings 1000000] [--seed S] [--frames 3600] [--out <dir>] [--layering child|content]
```

The shell always measures the overlay layout with vsync off, so the compositing self-test never runs. The window is asked for 2560 by 1440 physical pixels (decision 0002); the surface size really obtained is in the report, and a different size is noted. The shell requests the next frame as soon as one is presented, so frames are not paced by a timer. `--layering` is the same switch as for the interactive shell (#13); run both if it is not yet known which one works on a machine.

Files: `<label>-shell-frame.json` (report schema as for `frame`) and `<label>-shell-frame-times.csv` (frame, shell_ms, busy_ui_ms, select_ms, instances, draw_calls). The report has `frame_ms.shell` and `frame_ms.shell.busy_ui` (99th percentile as the value, the same statistics as `frame_ms.window`), `instances.max`, `draw_calls.max`, the present mode, the surface size, the web view kind and version, and `params.path_hash`, which must equal the `frame` report's. The exit code is 0 when the files were written, even if a pass was not measured (the notes say why).

Steps for Jon: `docs/reports/m0/shell-frame-run.md`.

## `webmap-frame` (decision 0016, informational)

The same path flown by the renderer compiled to WebAssembly inside the webview, run by `atlas-app --bench webmap-frame --host-label <label>`, not by `atlas-bench`. Every measurement is `no_budget`. Files: `<label>-webmap-frame.json` and `<label>-webmap-frame-times.csv`. Steps, report contents and WebGPU availability per webview: [`webmap.md`](webmap.md). Side-by-side with the native runs: [`webmap-comparison.md`](webmap-comparison.md).

## `input` suite (M0 gate: forwarded input within 4 ms)

Runs inside the shell, not in `atlas-bench`, because it needs the webview: `atlas-app --bench input --host-label <label>` writes `<label>-input.json`. Steps, options, what the report holds and what to check by hand: [`input-run.md`](input-run.md).

## Gate report (#15)

`GATE.md` puts every M0 gate number beside its budget, the machine it came from and whether it was measured or is still missing. The part between the markers is generated; the sections after it are written by hand and survive regeneration.

```
cargo run --release -p atlas-bench -- gate [--dir docs/reports/m0] [--out docs/reports/m0/GATE.md] [--hosts <hosts.toml>] [--require-complete]
```

### Steps for Jon after the runs

1. Put the report JSON files and the filled-in `overlay-<os>.md` result files in `docs/reports/m0/` (the benchmarks write there by default). An overlay row counts only when its `Host label` line holds the exact label from `hosts.toml`, a report from that label on that system exists, and the `Verdict` line keeps its form with one word (`yes`, `partly` or `no`) in place of the choices (see `overlay-run.md`). Commit the JSON files; the `*-times.csv` files are optional (they can be large) and the gate command ignores them.
2. Check `hosts.toml` lists each host label you used (the labels in it, `m1-mac` and `win-6700xt`, are examples: change them to the labels you really used): `role = "m1-reference"` for the M1 Mac, `role = "other"` for the Windows desktop. A label that is not listed fills no row. Add an `intel-reference` entry only if an integrated-Intel laptop is ever measured.
3. Run the command above. It prints a one-line summary and rewrites the generated part of `GATE.md`. A JSON file in the folder that cannot be read as a report (truncated, not a report) produces a WARNING at the top of the generated part and on stderr, and `--require-complete` fails; its rows read missing until it is restored or the benchmark is re-run. A `--hosts` path that does not exist, or an `--out` folder that does not exist, is an error.

### How rows are filled

- Frame and index rows are filled only by a host with the matching role. A host with role `other` appears under "Additional machines" and never fills a reference row (decisions 0001 and 0017).
- Input rows are per operating system, from the `invoke` transport, synthetic events, worst of pointer, wheel and key; a table beside them shows all three transports. The overlay row's value column keeps the exact words written in the result file (for example "partly"). Overlay rows are read from the `Verdict` line of `overlay-<os>.md`: `yes` passes, `no` and `partly` fail, the unfilled template reads as missing. `docked-<os>.md` is shown, not required.
- A report that did not meet the gate conditions (vsync on, wrong surface size, software adapter, index not cold or not the pinned commit, fewer than 10,000 input events) is **NOT VALID**. A value within its error bound of the limit is **INCONCLUSIVE**. Neither passes.
- Integrated-Intel rows and Linux rows that are missing read `missing (accepted for M0, decision 0017)`. They are counted separately and are never shown as passing.
- Two reports for the same row: the newest `started_utc` is used and the others are listed. Reports from different commits produce a warning.
- `--require-complete` exits non-zero when any required row is failing, inconclusive, not valid or missing without being an accepted gap.
