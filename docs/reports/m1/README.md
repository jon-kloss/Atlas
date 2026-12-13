# M1 frame benchmark (#118)

The M0 frame benchmark (`docs/reports/m0/README.md`, `frame` suite) re-run with everything M1 added, so the frame budget can be confirmed on Jon's Mac and each feature's cost is visible. The budgets are decision 0002 (frame p99 at most 16.6 ms, no frame over 33.3 ms, vsync off, 2560 by 1440 **physical** pixels), SDD 19 and decision 0004 (at most 4,000 instances, 200 draw calls), and SDD 18.5 and 19 (label placement at most 0.5 ms per frame, at most 60 labels). The number is judged only on the M1 Mac (decisions 0001, 0002, 0024); numbers from a software adapter or a CI runner prove the harness runs and are never quoted.

## What runs

`atlas-bench frame --features all|m0|<list>`, default `all`. The list names are `shapes`, `floors`, `labels`, `theme-night`, `theme-blueprint`, `hdr`, `msaa`, `bloom`, `fades`, `pick` and `2d`; a list turns on exactly what it names (`bloom` needs `hdr`; the two themes exclude each other, Night is the default).

| Switch | `all` | `m0` | What it is in the run |
| --- | --- | --- | --- |
| `shapes` | on | off | The kind mix of the synthetic city. Off, every file is a tower, as in M0. |
| `floors` | on | off | Facade floors from stand-in symbols from the seed (`synthetic_floors`, #107). |
| `labels` | on | off | Labels placed and drawn every frame with made-up names (`SyntheticLabels`, #111). |
| `hdr`, `msaa`, `bloom` | on | off | Render quality `high` (HDR target, tone map, 4x MSAA, full bloom) against `low` (the M0 path). `--quality` can only lower what the set asks for. |
| `fades` | on | off | Cross-fades between levels of detail (#112). Off, every change cuts. |
| `pick` | on | off | One hover pick per frame at the screen centre (#109), answered between frames. |
| `2d` | on | off | A second warmed-up and measured pass over the path in the 2D map (#115), reported in rows ending `.2d`. |
| theme | Night | Night | `theme-blueprint` draws in Blueprint (no bloom there, SDD 4.4). |

The measured loop is `MapRenderer::prepare_at` and `draw` (selection, label placement, draw calls) plus the pick request and answer. The renderer's quality governor is fed nothing, so its rung is fixed; an observe-only copy is fed the frame times and the steps it would have taken are reported. Low-power mode is never entered and `ATLAS_LOW_POWER` is ignored; the report says whether the adapter would have proposed it. Frame time is measured exactly as in M0, so `--features m0` is a like-for-like comparison on the same build.

`--ablate` also runs, **offscreen only** (a window cannot be opened twice in one process), once per switch turned off (`no-shapes`, `no-floors`, `no-labels`, `no-hdr` (takes bloom with it), `no-msaa`, `no-bloom`, `no-fades`, `no-pick`), once in Blueprint (`blueprint`) and once as M0 (`m0`). A variant that would draw exactly what the main run does is left out. It needs `--mode offscreen` or `--mode both`.

## Files

`<label>-frame.json` and `<label>-frame-times.csv` for the default run. Another feature set adds its name, `<label>-frame-m0.json`; each ablation adds its own, `<label>-frame-no-bloom.json` and `<label>-frame-no-bloom-times.csv`. The CSV holds the 3D pass only; the 2D frame times are in the report's `.2d` rows.

## What the report holds

Beside the M0 rows (`frame_ms.window`, `frame_ms.window.max`, `frame_ms.offscreen`, `gpu_pass_ms`, `instances.max`, `draw_calls.max`, `select_ms`, scene sizes; draw calls now include the tone map, bloom, pick and text draws):

- `label_place_ms` (p99, budget 0.5 ms under gate conditions only), `labels.max` (budget 60), `text_draw_calls.max`, `post_draw_calls.max`, `bloom_draw_calls.max`, `pick_draw_calls.max`.
- `picks_asked`, `picks_answered` and `picks_drawn` (pick draws and read-backs submitted). Hover requests coalesce and answers arrive between frames, so fewer answered than asked is normal; a pass with fewer than one in ten answered gets a note starting "PICKS NOT ANSWERED" (#276).
- `fades.max`, `fades_started`, `fades_popped` and `popped_fade_share`: popped over popped plus started, the share of changes of level that cut because both forms did not fit under the caps.
- `governor_would_step_down`, and in `params.m1.governor` the rung the renderer started and ended at (`renderer_rung_pinned` must be `true`), the observe-only governor's steps and lowest rung.
- `gpu_instance_bytes`, and `render.bloom` and `params.m1.bloom_in_force`: bloom in force after the device reduced it.
- With `2d` on, the same rows ending `.2d` and `frame_ms.window.2d`, `frame_ms.window.2d.max` and `frame_ms.offscreen.2d`. The frame-time budgets apply to them under the same gate conditions.
- `params.m1`: the feature set, each switch, the theme, labels on, the quality in force, the governor and low power (`in_force` is always `false`; `adapter_would_propose` names the reason the adapter would give).

Every measured frame is checked against 4,000 instances, 200 draw calls and 60 labels. A frame over a cap fails the run: the report is written, and the command exits with an error naming the frames. The frame-time budgets keep the M0 rule: only a window run under gate conditions (1,000,000 buildings, 3,600 frames, a verified 2560 by 1440 surface, a hardware adapter, vsync off) gets a verdict; anything else says `no_budget` and the notes say why.

## Steps for Jon (M1 Mac, label `m1-mac`)

Before the first run, once: `rustup` and the Xcode Command Line Tools as in `docs/reports/m0/README.md`. Plug in power, close other apps, turn off Low Power Mode in System Settings, and leave the machine alone while a run is on (do not move, cover or minimise the window, do not touch the mouse). The display must be able to give a 2560 by 1440 physical-pixel window (see the M0 README).

1. Update and build.

```
git checkout main
```

```
git pull
```

```
cargo build --release -p atlas-bench
```

2. The M1 run: window and offscreen, everything on.

```
cargo run --release -p atlas-bench -- frame --host-label m1-mac --out docs/reports/m1
```

3. The M0 workload on the same build, for the comparison.

```
cargo run --release -p atlas-bench -- frame --host-label m1-mac --features m0 --out docs/reports/m1
```

4. The ablation: the cost of each feature, offscreen.

```
cargo run --release -p atlas-bench -- frame --host-label m1-mac --ablate --mode offscreen --out docs/reports/m1/ablation
```

5. Check the printed lines and the JSON of step 2. It counts only if all of this holds: `"present_mode"` is not `Fifo`; `"surface_width": 2560` and `"surface_height": 1440`; `params.m1.bloom_in_force` is `full` and `params.m1.quality_in_force` is `hdr+msaa4`; `params.m1.labels_on` is `true`; `params.m1.governor.renderer_rung_pinned` is `true` and `renderer_rung_start` is `full`; `params.m1.low_power.in_force` is `false`. The rows `frame_ms.window`, `frame_ms.window.max`, `label_place_ms`, `labels.max`, `instances.max` and `draw_calls.max` (and their `.2d` rows) say `PASS` or `FAIL`. If any says `----`, or a note says "NOT VALID", "No gate verdict" or "Windowed run not measured", the run did not count: read the notes. A note "PICKS NOT ANSWERED" means hover answers were lost; send the report to the orchestrator.
6. Commit the files in `docs/reports/m1/` (the JSON and CSV, and the `ablation` folder) on a branch named `reports/m1-mac-frame` and push it, or hand them to the orchestrator.

A failed budget stops M1 work for Jon's decision (handoff section 14): say which rows failed, with the numbers, and the ablation shows which feature to look at first. A feature's cost is the difference between `frame_ms.offscreen` and `gpu_pass_ms` in the main ablation run (`m1-mac-frame.json` in the `ablation` folder) and in its `no-<feature>` variant.

The runs are long: the main run flies the path three times per mode (warm-up, measured, and the 2D pass with its own warm-up), and the ablation makes one offscreen run per variant. These durations were not measured here; expect the whole sequence to take well over half an hour.

## Smoke run in a Linux container (what was done here)

Without a GPU: Mesa's software Vulkan driver and a virtual display. The timings are never numbers to quote.

```
sudo apt-get install -y mesa-vulkan-drivers libxkbcommon-x11-0 xvfb
```

```
ATLAS_REQUIRE_ADAPTER=1 xvfb-run -a cargo run --release -p atlas-bench -- frame --host-label smoke --buildings 20000 --frames 60 --mode both --size 640x360 --out target/reports
```

```
ATLAS_REQUIRE_ADAPTER=1 cargo run --release -p atlas-bench -- frame --host-label smoke --buildings 20000 --frames 60 --mode offscreen --size 640x360 --ablate --out target/reports/ablation
```

CI runs the first offscreen form with `--features all` as a smoke test (decision 0011).

# M1 gate report (#148)

`docs/reports/m1/GATE.md` is the page Jon reads to decide whether M1 is done. It is written from the result files in this folder and shows anything missing as missing.

```
cargo run --release -p atlas-bench -- gate --milestone m1
```

Only the part between the `gate:begin` and `gate:end` markers is rewritten; the sections after it (what was not verified, deviations, recommendation, Jon's decision) are written by hand and survive. `--require-complete` exits non-zero while any required row is failing, inconclusive, not valid or missing. Accepted gaps and the deferred Windows row do not block it and are never passes. `gate` without `--milestone` still writes the M0 page from `docs/reports/m0`.

## Inputs

| Row group | File | Produced by |
| --- | --- | --- |
| Layout determinism | `<label>-layout-determinism-<repo>.json`, one per repository ripgrep, tokio, excalidraw, django, bevy, from the M1 Mac (`m1-mac`) | `docs/reports/m1/layout-determinism-run.md` |
| Layout stability | `<label>-layout-replay-<repo>-500.json`, one per repository, 500 commits, window 100 | `docs/reports/m1/layout-replay.md` |
| Findability, 3D | `findability/results/P1.toml` (required, decision 0042); `P2.toml` to `P5.toml` are shown, not required | `docs/reports/m1/findability/README.md` |
| Information only | findability 2D (same files), determinism reports from other hosts, and any other report in the folder | the same commands |

`hosts.toml` maps host labels to roles. A determinism report counts only from a macOS arm64 host whose label has role `m1-reference`. Reports from the cloud container are shown as "not counted". Replay reports count from any host (a replay is not a timing); the host label is printed beside each row.

## Rules the page applies

- **Determinism:** pass when the Mac has a report for each of the five repositories and every one has two runs with equal lock hashes and `lock_identical` true. One run, or hashes and flag that disagree, is not valid. Different hashes fail. A cross-system hash comparison is shown when two systems have the same repository commit; a difference is shown, never failed (SDD 5.1).
- **Stability:** per repository, the worst window of 100 commits over at least 500 commits. Judged on the counts (`moved * 100 < 2 * plots`), so 1.99% passes and 2.00% fails; the percentage is cut, not rounded. Fewer than 500 commits, a window other than 100, or a report whose counts and `gate_windows_over_budget` disagree is not valid.
- **Findability:** the single required row, P1, passes with 3 of 3 targets found in 3D within the limit and fails with fewer (decisions 0028 and 0042). A P1 file that fails `atlas-bench findability check`, or a kit problem, makes the row not valid, with the file named. No P1 is missing. P2 to P5 and 2D are information; an invalid extra file is a warning. The page notes that the SDD 24 risk "3D is harder to read than 2D" stays open on one participant; five participants are tested at M3.
- **Places:** Windows x64 is deferred (decision 0024); Linux desktop and Intel laptop are accepted gaps (decision 0017). None is a pass.
