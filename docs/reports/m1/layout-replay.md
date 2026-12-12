# Layout stability replay (M1 gate, story #96)

The M1 gate for layout stability (SDD 20, 23.1, 23.3, decision 0030): replay the last 500 first-parent commits of each pinned repository and check that fewer than 2% of plots move in every window of 100 commits, leaving out files the commits themselves move to another directory.

## Run it

Fetch the repositories outside this repository. excalidraw, django, tokio and ripgrep fetch 2,500 commits of history by default; bevy needs the depth named. Replace the folder with any folder outside the repository.

```
export ATLAS_TEST_REPOS="$HOME/atlas-test-repos"
```

```
cargo run --release -p atlas-testrepos -- fetch ripgrep tokio excalidraw django
```

```
cargo run --release -p atlas-testrepos -- fetch bevy --history 2500
```

Then one command per repository:

```
cargo run --release -p atlas-bench -- layout-replay --host-label m1-mac --repo "$ATLAS_TEST_REPOS/ripgrep" --out docs/reports/m1
```

```
cargo run --release -p atlas-bench -- layout-replay --host-label m1-mac --repo "$ATLAS_TEST_REPOS/tokio" --out docs/reports/m1
```

```
cargo run --release -p atlas-bench -- layout-replay --host-label m1-mac --repo "$ATLAS_TEST_REPOS/excalidraw" --out docs/reports/m1
```

```
cargo run --release -p atlas-bench -- layout-replay --host-label m1-mac --repo "$ATLAS_TEST_REPOS/django" --out docs/reports/m1
```

```
cargo run --release -p atlas-bench -- layout-replay --host-label m1-mac --repo "$ATLAS_TEST_REPOS/bevy" --out docs/reports/m1
```

Options: `--commits N` (default 500; 2000 for the SDD 24 wasted-area check, which has no budget), `--window N` (default 100; the budget applies only at 100). A checkout with fewer than `N + 1` commits on its first-parent chain is refused with the `--history` to fetch.

Each run writes `<host-label>-layout-replay-<repo>-<commits>.json` and prints one line per measurement. The gate is `gate_windows_over_budget`, which must be 0 (`PASS`). `invariants_ok` checks the final layout against the #88 invariants.

## What it measures

Per commit, from git objects with nothing checked out (`crates/atlas-bench/src/suites/layout_replay/`):

- **Files**: the files the walk would index. Left out as the walk leaves them out: `.git`, `.atlas`, vendored folders (`skip_dirs`), `[index] ignore` of `.atlas/atlas.toml`, and paths matched by the tree's `.gitignore` and `.ignore` files; submodules. At `HEAD` the replay's file count equals `atlas-walk`'s on the checkout for django (7,016), bevy (3,093) and excalidraw (1,116).
- **Kind and measure**: `atlas-walk` classification with `.gitattributes`; assets by bytes, every other file by code lines from `atlas-parse` (non-blank lines for files over 2 MB and languages without a grammar); symbolic links measure 0. A Git LFS pointer is an asset of the size it names, as the walk reads it (#69).
- **Identity**: `atlas_core::identity::assign_files` with git's renames (50% similarity) and BLAKE3 content hashes.
- **District plan**: `atlas_walk::discover_units` and `atlas_layout::plan_tree` each commit. The plan stays as surveyed (the issue's assumption): a unit stays while files remain under its folder; a new unit joins only over a new folder; a unit that appears over files already placed, or whose arrival would regroup the plan (SDD 4.1: one unit, or more than 24), is deferred to a re-survey (`units_deferred`).
- **Changes**: the two plans are compared and the difference applied with `Replay::step` (annex and hold, decision 0030).
- **First-commit times** of the starting tree: a first-parent walk back through the fetched history (earliest addition of the path, following renames). Files added later get their commit's author time.

The metric is `atlas_layout::Replay`'s: the gate share leaves out files a commit of the window moves to another directory; the every-move share counts every move and has no budget.

## Where the suite can differ from the indexer

The suite has its own per-commit pipeline and does not use `atlas-index` (#79). A later story can switch it to the indexer. Until then, the two can differ here:

- **Ignore handling.** The suite applies `.gitignore` and `.ignore` from git blobs with its own rule: the deepest file with an opinion decides, and a folder that is left out leaves out everything below it. The walk uses the `ignore` crate's directory walk on disk. Matching should agree but is not shared code. Non-UTF-8 paths are matched as empty here.
- **Vendored pruning** (#67). The suite uses `WalkRules::is_pruned` with the walk's default `skip_dirs` on every ancestor folder. The walk prunes while it descends. The rules are the same, but the code paths differ.
- **Unit discovery.** Both call `discover_units`. The suite reads manifests from blobs, the indexer from disk with `disk_reader`, which refuses symbolic links.
- **Unit ids.** The suite uses `NodeId::derive(root, "", Unit)` and does not follow a unit folder that moves (`assign_containers` rule 2).
- **Bytes.** The suite reads stored blob bytes, with no line-ending conversion and no filters. The indexer reads the files on disk.
- **First-commit times.** The suite walks the first-parent chain from the starting commit. `atlas_git::first_commit_times` walks every commit reachable from `HEAD`. Files older than the fetched history get the oldest fetched commit's time.
- **Symbolic links.** The walk follows a link inside the root (#69): a file link is measured like its target, and a folder link is walked. The suite keeps every link as one entry measuring 0 lines and does not follow it. Following links in git objects means resolving targets in the tree, which was left for the switch to the indexer.
- **Grouping.** The suite does not apply `.atlas/atlas.toml` custom districts.

## Results, Linux cloud container

These are cloud-container results, not results from Jon's machines. Machine: Linux cloud container, 4 vCPU Intel Xeon @ 2.10 GHz, 16 GB memory, release build. Not one of Jon's machines. The numbers other than `wall_s` are deterministic: the Mac must reproduce them exactly with the same Atlas commit and the same fetched history. Reports: `linux-cloud-layout-replay-<repo>-500.json` in this folder. Each repository was replayed twice; the two reports were identical apart from the start time and `wall_s`.

| Repository | Gate share, worst window | Windows at or over 2% (gate) | Every-move share, worst window | Windows at or over 2% (every move) | Plots, start to end | Files moved to another directory | Units deferred | Wasted area, start to end | Invariants | Wall time |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| ripgrep | 0.00% | 0 of 401 | 0.95% | 0 | 210 to 231 | 3 | 0 | 49.2% to 47.9% | pass | 8.1 s |
| tokio | 0.00% | 0 of 401 | 0.00% | 0 | 796 to 886 | 0 | 0 | 38.9% to 37.0% | pass | 11.6 s |
| excalidraw | 0.00% | 0 of 401 | 70.76% | 178 | 658 to 1,116 | 864 | 1 | 41.9% to 66.0% | pass | 28.9 s |
| django | 0.00% | 0 of 401 | 0.00% | 0 | 6,954 to 7,016 | 0 | 0 | 46.3% to 46.1% | pass | 52.8 s |
| bevy | 0.00% | 0 of 401 | 2.69% | 68 | 2,931 to 3,093 | 90 | 0 | 57.1% to 54.0% | pass | 35.0 s |

All five pass the gate on this machine. The layout itself moved no plot in any window: every move counted in the every-move share is a file the history moved to another directory.

- **excalidraw**: worst every-move window commits 106 to 206; commit 114 (`d6cd8b78`) moves 496 files to other directories. Commit 112 (`f14ad61b`) adds `excalidraw-app/package.json` over files already placed: that unit is deferred.
- **bevy**: worst every-move window commits 251 to 351; commit 337 (`cdffa0dd`) moves 53 files, commit 305 (`5ccb729f`) 18.

History fetched (first-parent commits at `HEAD`): ripgrep 2,307 and tokio 4,194 (whole history: a depth-2,500 fetch reaches every commit), excalidraw, django and bevy 2,500 (shallow). Starting files older than the fetched history, which share the oldest fetched commit's time and are ordered by path (the issue's assumption): excalidraw 235 of 658, django 6,692 of 6,954, bevy 2,521 of 2,931, ripgrep and tokio 0. A fetch of another depth gives other first-commit times and can give other numbers.

## Not verified here

- Jon's Mac: not run. Reports for the gate come from `--host-label m1-mac`.
- Measures match the indexer's for every file only in so far as both use the same `atlas-walk` and `atlas-parse` functions; the index pipeline (#79) is not merged and was not compared.
- `--commits 2000` (SDD 24 wasted area) was not run for this report.
- Custom districts and renames from `.atlas/atlas.toml` are not applied to the plan (the replay plans with the default grouping); none of the five repositories has that file.
