# Atlas: notes for every session

Read this first. It is short on purpose. Keep it current when a command or convention changes.

## What Atlas is

- Atlas turns any code repository into one continuous 3D city map a developer can fly through, question, and jump from into their editor.
- Rust core, indexer and renderer (tree-sitter, wgpu). Tauri 2 interface in TypeScript and React, drawn as a transparent web layer over the natively rendered map.
- Local first. It never runs the code it analyses.
- **Source of truth: `docs/SDD.md`.** Jon's answers to open questions are in `docs/decisions/`. Both outrank everything else, including this file.
- `docs/prototype/atlas-prototype.html` is a mood reference only. Never reuse its code or data model.

Jon owns the product. The **orchestrator** session plans, assigns, reviews and merges, and is the only session that talks to Jon. See `HANDOFF.md` for the orchestrator's own instructions.

## Rules

1. **The SDD decides.** Do not change a decision in it or fill a gap with a guess. A conflict or gap goes to Jon through the orchestrator.
2. **Be honest about results.** Never report a test, benchmark or check as passing unless you ran it and saw it pass. Give measured numbers with the machine they came from. Say plainly what you did not verify.
3. **Check current docs before using a library.** wgpu, Tauri, wry, tree-sitter and friends change quickly. Confirm versions and APIs from their documentation or source at the time of writing.
4. **`main` stays green.** No direct pushes of code to `main`. Everything goes through a pull request with passing CI. If `main` breaks, revert first and fix after.
5. **No copied code.** Atlas is Apache-2.0. Celesketch has no licence: read nothing from it into this repo. The same goes for any other tool. Ideas only.
6. **No secrets in the repo.** No keys, tokens, personal paths or real hostnames.
7. **Stay in scope.** A session works on its story and nothing else. A needed change outside the story is raised, not made.
8. **Write things down.** Context does not survive. Decisions, state and plans live in files and issues.
9. **Never wait for Jon.** No session except the orchestrator asks Jon anything or waits for a human. Every question, sign-off request and blocker goes to the orchestrator, which answers (decision 0019). If you would otherwise stop and ask a person, send the orchestrator a message and carry on with whatever does not depend on the answer.
10. **Keep output short.** Nobody reads your working output and it costs tokens. Do not narrate, restate command output or summarise what you are about to do. Message the orchestrator only with what it needs to act: a real sign-off request, a blocker, or the final report. Never trim honesty: failures and anything not verified are always reported (decision 0022).

## Repo layout

Target layout from SDD 18.1. Most of it does not exist yet; a crate is created by the first story that needs it.

```
Cargo.toml            workspace root
crates/
  atlas-core          shared types: ids, node and edge kinds, metrics, errors
  atlas-walk          file discovery, ignore rules, watching
  atlas-parse         tree-sitter parsing, symbols, complexity, error graph, risk rules
  atlas-resolve       references to edges, SCIP import
  atlas-adapt         framework adapters
  atlas-git           history, blame, churn, renames
  atlas-graph         SQLite store and graph queries
  atlas-index         cold index pipeline: walk, units, parse, store, progress events
  atlas-layout        grid packing, rules for change, lock file, ground tiles
  atlas-scene         graph + layout + lens -> instance buffers, labels, ribbons
  atlas-render        wgpu renderer
  atlas-api           typed commands and events for the interface
  atlas-ai  atlas-mcp  atlas-bridge  atlas-snapshot
  atlas-app           Tauri shell
  atlas-cli           the `atlas` command
  atlas-web           WebAssembly snapshot viewer
  atlas-bench         (M0) benchmark harness and report format
ui/                   TypeScript, React, Vite, CodeMirror 6 (pnpm)
docs/SDD.md           design document
docs/decisions/       decision records, NNNN-short-title.md
docs/plan/            STATUS.md, backlog.md, dependency-map.md, QUESTIONS.md, test-repos.md
docs/reports/m0/      benchmark reports from real machines
```

`atlas-core`, `atlas-graph`, `atlas-layout`, `atlas-scene` and `atlas-render` must have no desktop-only dependencies: they compile to WebAssembly later.

## Commands

Whoever adds or changes a command updates this table in the same pull request.

| Task | Command | Exists |
| --- | --- | --- |
| Build | `cargo build --workspace` | yes |
| Test | `cargo test --workspace` | yes |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | yes |
| Format check | `cargo fmt --all -- --check` | yes |
| Licence check | `cargo deny check` | yes |
| Benchmarks | `cargo run --release -p atlas-bench -- <suite> --host-label <label> [--out <dir>] [--repo <path> --threads N --cold --run-id <id>] [--buildings N --seed S --size WxH --mode window\|offscreen\|both --frames N --quality high\|hdr\|msaa\|low --features all\|m0\|<list> --ablate]` | yes (`selftest`, `index`, `frame`; the input, shell-frame and web map benchmarks run inside `atlas-app --bench`) |
| Frame benchmark | `cargo run --release -p atlas-bench -- frame --host-label <label> [--quality high\|hdr\|msaa\|low] [--features all\|m0\|<shapes,floors,labels,theme-night,theme-blueprint,hdr,msaa,bloom,fades,pick,2d>] [--ablate]` (default features `all`, the M1 scene; `m0` is the M0 workload; `--ablate` runs offscreen only, one report per switch off; a frame over 4,000 instances, 200 draw calls or 60 labels fails the run; the report records the render quality in force; gate defaults: 1,000,000 buildings, 2560x1440, both modes, 3,600 frames; needs a GPU and a display for window mode); steps in `docs/reports/m0/README.md` | yes |
| M1 frame benchmark (gate) | `cargo run --release -p atlas-bench -- frame --host-label m1-mac --out docs/reports/m1` (also with `--features m0`, and `--ablate --mode offscreen --out docs/reports/m1/ablation`; judged on the M1 Mac only; steps and the checklist in `docs/reports/m1/README.md`) | yes |
| Index benchmark | `cargo run --release -p atlas-bench -- index --host-label <label> --repo <path-to-linux> [--cold]`; steps in `docs/reports/m0/README.md` | yes |
| Gate report | `cargo run --release -p atlas-bench -- gate [--milestone m0\|m1] [--dir docs/reports/m0\|m1] [--out <file>] [--hosts <toml>] [--require-complete]`; maps host labels via `hosts.toml` in that folder; rewrites only the generated part of `GATE.md` there (`docs/reports/m1/GATE.md` for `--milestone m1`: layout determinism, stability replay and findability rows); the `--out` folder and a given `--hosts` file must exist | yes |
| Renderer viewer | `cargo run -p atlas-render --example viewer --release [-- --no-vsync --buildings N --seed S --frame-cap 30\|60\|display --reduced-motion]` (needs a GPU and a display; T switches theme, L switches lens, 2 switches between 3D and 2D, H lights a highlight set (every 7th module and every 50th file) and H again clears it, M cycles six quality settings: full, bloom-half, no-bloom, no-aa, MSAA only, low; the title shows the quality rung in force, which steps down by itself when the frame rate drops; `ATLAS_LOW_POWER=on\|off\|auto` sets low-power mode, and the viewer prints `low power: on (reason)` when it is in force, which it is by default on a software adapter) | yes |
| Map screenshots | `cargo run --release -p atlas-shots -- write [--out target/shots] [--only NAME]` (draws every scene, 27 in all: settled views, two highlight-set scenes, six frames of the scripted fly-over, cross-fade, 2D-switch and lens-blend mid-frames at injected clock times, a selected tower and quality rungs; compares with `crates/atlas-shots/references`, writes `index.html` and failure images; exit 1 on failure; also `cargo test -p atlas-shots`; needs `ATLAS_REQUIRE_ADAPTER=1` and Mesa lavapipe on Linux to compare) | yes |
| Regenerate map references | `ATLAS_REQUIRE_ADAPTER=1 cargo run --release -p atlas-shots -- update [--only NAME]` (Linux with mesa-vulkan-drivers and no GPU; refuses on other adapters; a story that changes the look runs it and says so in its pull request) | yes |
| Text atlas bake | `cargo run --release -p atlas-fontbake [-- --fonts <dir> --out <dir>]` (rewrites `crates/atlas-render/assets/text/` from `assets/fonts/`; run only when the fonts, glyph set or bake settings change) | yes |
| File walk | `cargo run --release -p atlas-walk --example walk -- <folder>` | yes |
| File watcher | `cargo run --release -p atlas-walk --example watch -- <folder> [--poll] [--measure N]` (prints each batch of changes; `--poll` uses the polling backend; `--measure N` times save-to-batch over N writes) | yes |
| Units and containment | `cargo run --release -p atlas-walk --example units -- <folder>` (units found from manifests, then counts of units, modules and files) | yes |
| Generated and vendored report | `cargo run --release -p atlas-walk --example detect_report -- <folder> [--list N]` (counts of generated, minified and vendored files, vendored folders, and sample generated paths) | yes |
| Git info | `cargo run -p atlas-git --example info -- <folder>` (repository state as Atlas reads it; desktop only, not WebAssembly) | yes |
| First-commit times | `cargo run --release -p atlas-git --example first_commits -- <folder> [--threads N] [--count N]` (walk totals, oldest and newest files) | yes |
| Commit changes | `cargo run --release -p atlas-git --example changes -- <folder> [<40-hex commit>] [--replay N] [--loose F]` (one commit's changes like `git show --name-status -M`; with `--replay`, timing and renames under the 50% threshold for the newest N first-parent commits) | yes |
| History walk | `cargo run --release -p atlas-git --example history -- <folder> [--threads N] [--max-files N] [--count N]` (counts only: commits, merges, file changes, lines, authors, oldest time, complete or not, peak memory, top files by commits) | yes |
| Changes-with pairs | `cargo run --release -p atlas-git --example cochange -- <folder> [--threads N] [--count N]` (pair count, times, peak memory, top pairs) | yes |
| Blame | `cargo run --release -p atlas-git --example blame -- <folder> (<file> \| --all) [--threads N] [--each] [--names]` (lines per author number; `--all` blames every file with timing; `--each` lists the slowest; `--names` prints personal data, never paste its output into the repo) | yes |
| Live layout change timing | `cargo run --release -p atlas-layout --example live_change -- [--files N] [--changes N] [--batches N] [--batch-size N] [--seed S] [--growth annex\|sdd\|push\|parent\|hybrid:N] [--rule3 hold\|sdd\|nudge]` (defaults 1,000,000 files, 20,000 single changes, 20 batches of 1,000, growth annex and rule 3 hold, which are SDD 4.3 rules 4 and 3; the other rules are spike #178 research; prints per-kind median, p99 and max in µs, rows for changes that relocated a container or grew the city, batch timing, resident memory on Linux, and annex and held counts) | yes |
| Replay stability (synthetic) | `cargo run --release -p atlas-layout --example replay -- [--files N] [--commits N] [--seed S] [--window N]` (defaults 20,000 files, 500 commits, seed 1, window 100; report on stdout, timings on stderr; prints the every-move share and the gate share, which leaves out files the commits move to another directory, and judges the gate share) | yes |
| Replay rules (spike #178) | `cargo run --release -p atlas-layout --example replay_rules -- (--history FILE \| --synthetic [--files N] [--commits N] [--seed S]) [--rules sdd,push,parent,annex,hybrid:N] [--slack 112,125,150] [--rule3 sdd,nudge,hold] [--window N] [--twice]` (candidate growth rules against the stability budget; histories from `python3 -I docs/research/layout-stability/git_history.py <repo> --commits N`; all tables: `docs/research/layout-stability/run.sh`) | yes |
| Layout stability replay (M1 gate) | `cargo run --release -p atlas-bench -- layout-replay --host-label <label> --repo <path> [--commits 500] [--window 100] [--out docs/reports/m1]` (replays the newest commits through the layout rules for change; the gate is `gate_windows_over_budget`, which must be 0; needs the repository fetched with enough history; steps and results in `docs/reports/m1/layout-replay.md`) | yes |
| Layout determinism (M1 gate) | `cargo run --release -p atlas-bench -- layout-determinism --host-label <label> --repo <path> [--out <dir>] [--threads-a N --threads-b M]` (two cold runs in separate cache folders, one lock; exit 1 if the locks differ; the report has `lock_blake3`, which must be equal across systems; steps in `docs/reports/m1/layout-determinism-run.md`) | yes |
| Findability kit check | `cargo run --release -p atlas-bench -- findability check [--dir docs/reports/m1/findability] [--repos <folder of fetched test repos>]` (validates tasks.toml, sheets and results/P1–P5.toml; with `--repos` confirms every target at the pinned commit; prints "N of 1 required participants recorded (decision 0042)"; protocol in `docs/reports/m1/findability/README.md`) | yes |
| Teaching kit check | `cargo run --release -p atlas-bench -- teaching check [--dir docs/reports/teaching] [--repos <folder of fetched test repos>]` (validates tasks.toml, answer keys, sheets and results/P1–P5.toml; with `--repos` confirms every key source, quote, path and symbol at the pinned commit; scores results against the keys and prints totals per condition; no pass rule, decision 0040; protocol in `docs/reports/teaching/README.md`) | yes |
| Lock file timing | `cargo test --release -p atlas-layout --test lock -- --ignored --nocapture` (serialise and parse about 1,000,000 plots); the golden lock file is rewritten with `ATLAS_BLESS=1 cargo test -p atlas-layout --test lock golden_file` | yes |
| Determinism suite | `cargo test -p atlas-layout --test determinism` (golden lock files compared as bytes; regenerate them with `ATLAS_BLESS=1`, and explain any blessed difference in the pull request; fixtures come from `python3 -I crates/atlas-layout/tests/fixtures/determinism/gen.py`) | yes |
| Re-survey advice timing | `cargo test --release -p atlas-layout --test resurvey -- --ignored --nocapture` (fresh survey and advice time at 1,000,000 files) | yes |
| Scene stats | `cargo run --release -p atlas-scene --example scene_stats -- (--store <index.sqlite> \| --synthetic <files> \| --synth-graph <files>)` (scene built from a graph store written by the cold index, or from a synthetic graph; `--synth-graph` uses the synthetic graph that has edges, and `--store` also loads edges; prints build times, files placed and dropped, counts per shape and per level, the ribbon table, and ribbons per zoom level with Possible off and on: merged pairs, dropped pairs per reason, view time and the share that crosses a sibling plate; exactly one source, otherwise exit 2) | yes |
| Ribbon set timing | `cargo test --release -p atlas-scene --test ribbons timing -- --ignored --nocapture` (table build, views per grain and a one-file patch at 100,000 and 1,000,000 synthetic files) | yes |
| Highlight timing | `cargo test --release -p atlas-scene --test highlight -- --ignored --nocapture` (mask, plain and lit lens set, counts and worker message at 1,000,000 files) | yes |
| Lens set timing | `cargo test --release -p atlas-scene --test lens -- --ignored --nocapture` (time to build a lens set for 1,000,000 files) | yes |
| Label placement timing | `cargo test --release -p atlas-render --test labels -- --ignored --nocapture` (label placement time per frame over the scripted path against the 0.5 ms budget, labels per frame, frames cut off) | yes |
| Pick draws on the 1M city | `ATLAS_REQUIRE_ADAPTER=1 cargo test --release -p atlas-render --test pick -- --ignored --nocapture` (draws per pick over a sweep, NodeId table size) | yes |
| Scene worker update timing | `cargo test --release -p atlas-scene --test worker -- --ignored --nocapture --test-threads=1` (full build, one-file update, and edit, lens value, add and remove cases at 100,000 and 1,000,000 buildings: time, megabytes written, chunks rebuilt) | yes |
| Chunk equivalence | `cargo test --release -p atlas-scene --test chunks -- --ignored --nocapture` (chunked scene against a frozen copy of the M0 scene, and select time against it, up to 1,000,000 buildings) | yes |
| Zoom probe timing | `cargo test --release -p atlas-scene --test zoom -- --ignored --nocapture` (cost of the zoom-level probe per frame over the scripted path on 1,000,000 buildings) | yes |
| Fade reserve curve | `cargo test --release -p atlas-scene --test fade fade_reserve_curve -- --ignored --nocapture` (popped share, wait p95 and max, and select time on the scripted path at 1,000,000 buildings, 3D and 2D; `ATLAS_RESERVE_INSTANCES`, `ATLAS_RESERVE_WAITS`, `ATLAS_RESERVE_DRAWS` and `ATLAS_RESERVE_DRAW_CAPS` take lists) | yes |
| Floor table size | `cargo test --release -p atlas-scene --test floors -- --ignored --nocapture` (floor strip table size and build time at 1,000,000 files) | yes |
| Graph memory measurements | `cargo test --release -p atlas-graph --test memory -- --ignored --nocapture --test-threads=1` (load time and heap of the in-memory graph at 100,000 and 1,000,000 files) | yes |
| Edge load and patch timing | `cargo test --release -p atlas-graph --test memory edges_ -- --ignored --nocapture --test-threads=1` (synthetic symbol-grain edges at 100,000 and 1,000,000 files, about 7.5 file edges per file: load time, projection time, CSR heap, `file_edges_from` and `apply_edges` time for one file; builds a 1.3 GB store in a temp folder, about 3 minutes) | yes |
| Edge store measurements | `cargo test --release -p atlas-graph --test edges measure_bytes_per_row -- --ignored --nocapture` (empty store bytes, and edge site, name and edge bytes per row at 1,000,000 rows, site read time) and `cargo test --release -p atlas-graph --test edges measure_ref_name_index -- --ignored --nocapture` (the name table with and without its by-file index: bytes per row and each write path's time) | yes |
| Resolver core timing | `cargo test --release -p atlas-resolve --test measure -- --ignored --nocapture` (table build time and bytes per symbol, and fallback resolve throughput on 1 thread and all threads, on a synthetic 1,000,000-symbol input) | yes |
| Rust resolver fixture | `cargo test -p atlas-resolve --test rust` (`ATLAS_BLESS=1` rewrites `crates/atlas-resolve/tests/fixtures/rust_ws/expected.edges.txt`; explain the difference in the pull request) | yes |
| Rust resolver on test repos | `cargo test --release -p atlas-resolve --test rust measure_on_test_repositories -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (needs ripgrep and tokio fetched; prints crates and modules, inferred files, references per kind and confidence, imports followed, resolve time on 1 and all threads; `ATLAS_RUST_DUMP=<dir>` writes every edge to `<dir>/<name>.edges.txt`) | yes |
| Python resolver | `cargo test -p atlas-resolve --test python` (`ATLAS_BLESS=1` rewrites the fixture's `expected.edges.txt`; explain the difference in the pull request) and `cargo test --release -p atlas-resolve --test python measure_on_test_repositories -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (needs django fetched; references per kind and confidence, imports followed, resolve time; `ATLAS_PY_DUMP=<dir>` writes every edge) | yes |
| TypeScript and JavaScript resolver | `cargo test -p atlas-resolve --test typescript` (`ATLAS_BLESS=1` rewrites `crates/atlas-resolve/tests/fixtures/ts_mono/expected.edges.txt`; explain the difference in the pull request) and `cargo test --release -p atlas-resolve --test typescript measure_on_test_repositories -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (needs excalidraw fetched; imports by outcome, references per kind and confidence, resolve time) | yes |
| Name search | `cargo run --release -p atlas-graph --example search_names -- <index.sqlite> [<query>] [--limit N]` (builds the name index from a graph store; prints build time, query time and the top hits) | yes |
| Name search timing | `cargo test --release -p atlas-graph --test search -- --ignored --nocapture` (1,000,000 files and about 10,000,000 symbols: build time, heap, query times by query length on one thread and on all; `ATLAS_SEARCH_FILES` and `ATLAS_SEARCH_SYMBOLS_PER_FILE` change the size) | yes |
| Full-text search | `cargo run --release -p atlas-index --example search_text -- <folder> [--store FILE] [--limit N] [--columns ident,comment,string] [--queries FILE] [--prefix-last] [<words...>]` (ranked text query on an indexed folder; double quotes make a phrase, `*` after a word a prefix, `--prefix-last` searches as you type; prints hits and query times) and `cargo test --release -p atlas-index --test text measure_save_with_and_without_text -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (save cost with and without the text index); `text_variants` in the same crate measures other table layouts | yes |
| Topic search | `cargo run --release -p atlas-index --example search_topic -- <folder> [--store FILE] [--limit N] [--per-group N] [--repeat N] [--list] <words...>` (topic or plain word; prints evidence per source with times and matches grouped Strong, Likely, Mentioned with reasons and lines; applies the folder's `.atlas/topics.toml`) and `cargo test --release -p atlas-graph --test topic timing_at_one_million_files -- --ignored --nocapture` (store evidence at 1,000,000 synthetic files; `ATLAS_TOPIC_FILES`, `ATLAS_TOPIC_SYMBOLS_PER_FILE`) | yes |
| Blast radius benchmark | `cargo run --release -p atlas-bench -- blast-radius --host-label <label> [--files N --seed S --depth D --queries N --store <index.sqlite>] [--out <dir>]` (synthetic graph by default: 100,000 files, depth 3, 1,000 queries per group; the gate row is the p99 of the high in-degree group against 100 ms, judged on the M1 Mac only; exit 0 whatever the timing) | yes |
| Accuracy against SCIP | `cargo run --release -p atlas-bench -- accuracy --host-label <label> --repo <path> --scip <index.scip> [--store <index.sqlite>] [--lang rust\|python\|typescript] [--misses N] [--scip-max-bytes N] [--out <dir>]` (imports and calls precision and recall per language against the SDD 18.3 targets, not-comparable buckets, mapping rates; without `--store` cold-indexes into a temporary store; refuses a root mismatch, a stale index and low mapping; exit 0 whatever the ratios; misses list beside the report; reads index files only, never runs an indexer) and `cargo test --release -p atlas-resolve --test scip measure_large_index -- --ignored --nocapture` (reader time on a large synthetic index) | yes |
| Graph query timing | `cargo test --release -p atlas-graph --test queries -- --ignored --nocapture` (components, reach, landmarks, fan, hubs, file and module cycles at 100,000 and 1,000,000 synthetic files and an acyclic variant: time, resident growth, reach working set) | yes |
| atlas CLI | `cargo run --release -p atlas-cli -- index [<folder>] [--threads N] [--rebuild] [--json] [--dump FILE] [--cache-dir DIR] [--quiet] [--history [--blame]] [--links [--scip FILE]] [--check-golden NAME \| --write-golden NAME] [--golden-dir DIR]` (builds or refreshes the index with no window; `--history` stores git history, age and churn metrics and changes-with edges, `--blame` adds per-author line counts; `--links` runs the resolve stage after the index and stores edges, sites and the name index, reported in the text and `--json` output, and without it the links of an earlier run are removed; `--scip FILE` needs `--links` and replaces the resolver edges of the files a SCIP index covers with Exact ones, skips stale documents and refuses a mismatched or mostly stale index; exit 0 done, 1 failed, 2 usage, 3 another process holds the index, 5 golden mismatch; golden snapshots live in `testdata/golden`, are written and checked with `--links` for the four test repositories (`testdata/golden/README.md`), and need the repositories fetched at their default history depth; `ATLAS_CACHE_DIR` sets the cache root; the output and `--json` carry cache hits and misses, and `--json` carries `parse_cache_bytes` and `index_bytes_without_parse_cache` (decision 0041); `--problems` is a placeholder until #81); `cargo run --release -p atlas-cli -- [<folder>]` with no subcommand opens the app on that folder (looks in `ATLAS_APP`, beside the binary, the macOS bundle, then the path; exit 4 when the app is not found) | yes |
| atlas query | `cargo run --release -p atlas-cli -- query (blast-radius <path>[#symbol] \| path <from> <to> \| cycles \| unused \| landmarks) [<folder>] [options]` (answers from an index built with `atlas index --links`, which also runs the measure stage: reach, fan-in, fan-out, cycle size, landmarks and provisional unused marks; `atlas query <command> --help` lists the options); measure tests: `cargo test -p atlas-index --test measure` | yes |
| atlas doctor | `cargo run --release -p atlas-cli -- doctor [<folder>] [--json] [--cache-dir DIR]` (read-only report: graphics adapters, index state, grammar versions, editors found, and the layout the app last chose, read from `layout.json` in the cache root; a part it cannot read says `not available: reason`; the home folder prints as `~`) | yes |
| Cold index | `cargo run --release -p atlas-index --example index -- <folder> [--threads N] [--store FILE] [--dump FILE] [--problems N] [--no-cache] [--links] [--no-text]` (walks, finds units, counts lines, extracts symbols and writes the graph store; prints stage timings, store row counts, index size against source size and peak memory; `--dump` writes the deterministic text dump; `--problems N` lists the first N files with parse problems, 0 for all; `--no-cache` turns the parse cache off; prints `parse cache: N entries, B bytes`; `--links` extracts references and runs the resolve stage, then prints resolve counts, read, resolve and write time, rows and bytes per link table, index size with and without them, and the resolve stage's peak memory; `--no-text` leaves the full-text index out, otherwise the text tables' size is printed; also prints the parse cache size on disk and the index size without it, each as a share of source) | yes |
| Links determinism | `cargo run --release -p atlas-bench -- links-determinism --host-label <label> --repo <path> [--threads-a N --threads-b M] [--out <dir>]` (two cold indexes with links and measures at different thread counts; BLAKE3 of the dumps compared; exit 1 if they differ; the report has `dump_blake3`) | yes |
| Seeded edits against a cold index | `ATLAS_EDIT_REPOS=ripgrep,django cargo test --release -p atlas-index --test links_update seeded_edits -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (200 seeded edits through `apply_batch` with links, compared with a cold index; `ATLAS_EDITS`, `ATLAS_EDIT_TRACE`); results in `docs/reports/m2/back-end.md`; `seeded_line_edits` in the same file is the run of edits inside bodies, where the kept resolver state must be reused; `ATLAS_LINK_CHECK=1` makes any session compare every resolve on the kept state with a fresh build, and the edit tests always do | yes |
| Links golden | `cargo test -p atlas-index --test links` (`ATLAS_BLESS=1` rewrites `testdata/golden/fixture-repo-links.dump.txt`; explain the difference in the pull request) | yes |
| SCIP import | `cargo test -p atlas-index --test links_scip` (`ATLAS_BLESS=1` rewrites `crates/atlas-index/tests/expected/scip-<name>.dump.txt`; explain the difference in the pull request) and `cargo test -p atlas-resolve --test scip_import` | yes |
| Stored git history | `cargo run --release -p atlas-index --example history -- <folder> [--threads N] [--blame] [--again]` (cold index, then history: time split, rows and bytes per table, share of source, `churn_since` time; author names stay in the cache and are never printed) and `cargo test --release -p atlas-graph --test history -- --ignored --nocapture` (`churn_since` at 1,000,000 rows) | yes |
| CODEOWNERS labels | `cargo test -p atlas-index --lib owners` and `cargo test --release -p atlas-index --lib owners::tests::time_one_million_paths -- --include-ignored --nocapture` (time to label 1,000,000 synthetic paths against 301 rules; labels are computed on demand, nothing is stored) | yes |
| Briefing data | `cargo run --release -p atlas-index --example briefing -- (<folder> [--links] [--history] [--threads N] \| --store <index.sqlite>) [--out FILE]` (briefing and first-tour JSON; timings on stderr; never reads author names) | yes |
| Briefing tests and timing | `cargo test -p atlas-index --test briefing` (`ATLAS_BLESS=1` rewrites `testdata/golden/fixture-repo-briefing.json`; explain the difference in the pull request) and `cargo test --release -p atlas-index --test briefing measure_synthetic -- --ignored --nocapture` (100,000 and 1,000,000 synthetic files) | yes |
| Follow an open repository | `cargo run --release -p atlas-index --example follow -- <folder> [--threads N] [--cache-dir DIR] [--links]` (opens like the app and prints each change; Enter stops; `--links` keeps links up to date and prints, per update and background step, files re-resolved, referrers, deferred, files written, files with changed edges and the link time split) | yes |
| Incremental update timing | `cargo test --release -p atlas-index --test update measure_save_and_branch_switch -- --ignored --nocapture` (save to Changed median and p95 over 200 saves of a 300-line file; a 1,000-file branch switch) and `cargo test --release -p atlas-index --lib restructure_cost -- --ignored --nocapture` (add or change one file at 100,000 and 1,000,000 files) | yes |
| Incremental random edits | `ATLAS_RANDOM_SECS=600 cargo test --release -p atlas-index --test update random_edits_ten_minutes -- --ignored --nocapture` | yes |
| Link update timing | `cargo test --release -p atlas-index --test links_update -- --ignored --nocapture` (`measure_link_updates`: 200 saves, 100 structural saves, add, rename and delete of 10 files each, a wide rename and resolver state at `ATLAS_LINK_FILES=10000,100000`; `measure_branch_switch_with_links` needs git; `measure_open_on_test_repositories` needs `ATLAS_TEST_REPOS`, `ATLAS_LINK_REPOS=tokio,django`: open, background relink time, peak memory, body saves); `links_random_edits_ten_minutes` in `--test update` is the random-edit run with links on | yes |
| Resolver state patching | `cargo test -p atlas-resolve --test patch` (seeded edits on the fixtures; the patched symbol table and language states must equal freshly built ones) and `cargo test --release -p atlas-resolve --test patch -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (the same on the test repositories, and `added_deleted_and_renamed_files_patch_like_a_fresh_build_on_test_repositories` for file adds, deletes and renames; `ATLAS_PATCH_REPOS`, `ATLAS_PATCH_STEPS`) | yes |
| Live update timing | `cargo run --release -p atlas-app --example live_update -- <folder> --file <path in the folder> [--saves N] [--cache <dir>] [--via-save]` (opens like the app with the watcher, rewrites the file N times, default 50, and puts it back; `--via-save` writes through the code panel's save and prints `save_file_ms`; prints save-to-map median, p95 and max and the watch_to_index, index and apply parts; run on a copy) | yes |
| Live run cost | `cargo test --release -p atlas-app --test live_cost -- --ignored --nocapture` (graph copy time and heap, plan tree, LiveLayout, scene input and lens at 100,000 and 1,000,000 files) | yes |
| Symbol outline | `cargo run --release -p atlas-parse --example symbols -- <file-or-folder> [--threads N] [--no-refs]` (outline, imports and references of one file; for a folder, extraction totals with references per kind and per file median, p99 and max; `--no-refs` extracts symbols only) | yes |
| Reference cost | `cargo test --release -p atlas-parse --test refs_cost -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (tokio and ripgrep; `refs_cost_on_excalidraw_and_django` for TypeScript, JavaScript and Python: extraction time with and without references, cache bytes, references per file) | yes |
| Highlight a file | `cargo run --release -p atlas-parse --example highlight -- <file>` (highlight class counts and timing for one file; reports the skip reason for files over the limits) | yes |
| Line counts over test repos | `cargo test --release -p atlas-parse --test lines -- --ignored --nocapture` with `ATLAS_TEST_REPOS` set (checks total = blank + comment + code on tokio, django and excalidraw, and extraction time with and without counting) | yes |
| Test repositories | `cargo run --release -p atlas-testrepos -- fetch [name...] [--all] [--dir <path>] [--history <N\|full>]`; also `list`, `verify-pins`. Manifest: `testdata/repos.toml`; its `history` key sets the default depth (2500 for excalidraw, django, tokio, ripgrep; linux and chromium stay at depth 1). Default folder: `$ATLAS_TEST_REPOS`, else the OS cache folder; never inside the repo | yes |
| Web layer (`ui/`) | `pnpm --dir ui install --frozen-lockfile`, then `pnpm --dir ui build` (type-check and build into `ui/dist`) | yes |
| Web layer tests | `pnpm --dir ui test` (Node tests, then the Vitest DOM tests; `pnpm --dir ui test:dom` runs the DOM tests alone) | yes |
| Web layer end-to-end tests | `pnpm --dir ui e2e` (Playwright in Chromium against the mock backend; first time `pnpm --dir ui exec playwright install chromium`, or set `ATLAS_E2E_CHROMIUM` to an installed Chromium; report in `target/e2e/report/`). `pnpm --dir ui e2e:update` rewrites the reference screenshots (Linux only). Details: `ui/e2e/README.md` | yes |
| Mock backend in a browser | `pnpm --dir ui dev`, then open `http://localhost:5173/?mock=small` (also `empty`, `gap`, `indexing`, `big`, `inspector`, `updating`, `problems`, `problems-many`, `error`, `nogit`, `lowpower`); the page answers API commands from fixtures with no native shell | yes |
| Run the shell (dev) | `pnpm --dir ui dev` in one terminal, `cargo run -p atlas-app -- [<folder>] [--overlay-check] [--layering child\|content] [--transport invoke\|post-message\|websocket] [--buildings N] [--layout auto\|overlay\|docked] [--debug-opaque-page] [--self-test-capture] [--no-surface-thread] [--no-map] [--theme night\|blueprint] [--show-frame-rate] [--editor <id>]` in another (`--editor` picks the editor for Open in editor: vscode, cursor, windsurf, zed, jetbrains, sublime, xcode, visualstudio; default vscode; `ATLAS_EDITOR` sets it too, the flag wins; an unknown id exits 2; `ATLAS_LAYOUT` sets the layout too; `ATLAS_THEME` sets the theme too, the flag wins; `--show-frame-rate` adds the frame rate to the status area; `--no-map` starts no renderer and is refused with `--bench`; `<folder>` opens that folder as a repository and is refused with `--bench` and `--buildings`, a missing folder or a file exits 2). Docked-layout run steps: `docs/reports/m0/docked-run.md`; the docked arrangement check for M1: `docs/reports/m1/checks/docked.md`. Linux needs the Tauri packages listed in `.github/workflows/ci.yml` | yes |
| Open timing | `cargo run --release -p atlas-app --example open -- <folder> [--cache <dir>] [--times N]` (opens the folder headless, cold then warm, and prints `atlas open: mode= files= first_plots_ms= ready_ms= parsed= floors_ms= floors_mb=`) | yes |
| Bundle the shell | `pnpm --dir ui tauri build [--bundles app\|nsis\|deb]` (runs the Tauri CLI from the repository root). Run steps and checks: `docs/reports/m0/overlay-run.md` | yes |
| Input benchmark | `atlas-app --bench input --host-label <label> [--out <dir>] [--real-secs N] [--synthetic N] [--buildings N] [--layering child\|content] [--input-present-mode vsync\|no-vsync] [--no-surface-thread] [--synthetic-rate N] [--no-catch-up]` (bundled build; steps in `docs/reports/m0/input-run.md`) | yes |
| Shell frame capture | `cargo run --release -p atlas-app -- --bench shell-frame --host-label <label> [--buildings N --seed S --frames N --quality high\|hdr\|msaa\|low --out <dir> --layering child\|content]` (needs a GPU and a display, and `pnpm --dir ui dev` running or a bundled build; steps in `docs/reports/m0/shell-frame-run.md`) | yes |
| Linux layering prototype | `cargo run --release -p atlas-app --example linux_layering -- [--secs N --resize-at N --capture-at N --out DIR --docked\|--no-webview]` (Linux only; run scripts and steps in `docs/research/linux-layering.md` section 5) | yes |
| Web map module (wasm) | `cargo install wasm-bindgen-cli --version 0.2.130 --locked` once, then `pnpm --dir ui webmap:wasm` (builds `atlas-web` for wasm32 into `ui/public/webmap/`, not committed) | yes |
| Web map in the webview | `pnpm --dir ui dev`, then `cargo run --release -p atlas-app -- --webmap` or `-- --bench webmap-frame --host-label <label> [--out <dir>] [--buildings N --seed S --frames N --size WxH --quality high\|hdr\|msaa\|low]`; steps in `docs/reports/m0/webmap.md` | yes |
| WebAssembly build check | `cargo build --target wasm32-unknown-unknown -p atlas-core -p atlas-graph -p atlas-layout -p atlas-scene -p atlas-render -p atlas-web -p atlas-api` | yes |
| Regenerate API bindings | `cargo run -p atlas-app --example export-bindings` (writes `ui/src/api/bindings.ts`; the `atlas-app` test `tests/bindings.rs` fails while it is stale) | yes |
| Session fixture | `ATLAS_WRITE_FIXTURE=1 cargo test -p atlas-app --lib session` (rewrites `ui/src/state/fixture.json`, shared by the Rust and web tests; the test fails while it is stale) | yes |

## Conventions

- **Toolchain.** Latest stable Rust pinned in `rust-toolchain.toml`, edition 2024, `pnpm` for `ui/`, every crate `publish = false` (decision 0014).
- **Branches.** `story/N-short-slug` from the latest `main`, where N is the issue number.
- **Commits.** Conventional style: `type(area): summary`. Types: feat, fix, chore, docs, test, perf, refactor, spike.
- **Pull requests.** Title `type(area): summary (#N)`. Body: `Closes #N`, what changed, how it was tested with commands and results, measured numbers with the machine, approved deviations. Follow `.github/pull_request_template.md` once it exists. Squash-merged by the orchestrator only.
- **Tests.** Every story adds the tests in its test plan. Unit tests beside the code, integration tests in `tests/`. Anything deterministic by design (layout, generators) has a determinism test.
- **Dependencies.** Permissive licences only (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode). Anything else goes to Jon first.
- **Benchmarks.** One command, one JSON report per host, named by a host label and never the real hostname (decision 0015). CI only smoke-tests benchmarks in M0 (decision 0011). Gate numbers come from Jon's machines (decision 0001).
- **Planning files** (`AGENTS.md`, `CLAUDE.md`, `docs/plan/`, `docs/decisions/`) are edited by the orchestrator only.

## Session workflow

**Implementation session** (one story, clean context, own checkout):

1. Read this file, the story issue in full, and every SDD section and decision record it references.
2. Check the story's plan against `main` as it is now and against current library documentation.
3. To change any implementation detail, send the orchestrator a SIGN-OFF REQUEST and wait. If the plan stands, say so in one line and continue.
4. Work only on `story/N-short-slug`, branched from the latest `main`.
5. Implement, add the tests, run format, lint, the full test suite and any benchmark the story names.
6. Push and open a pull request against `main`.
7. Run the code-review skill in a sub-agent on the pull request. Fix each finding or reply on the pull request with why it does not apply. CI must be green.
8. Send STORY COMPLETE with the pull request link. Do not merge. Do not start another story. If stuck after a few attempts, send BLOCKED and stop.

**Functional test session:** builds the latest `main` from scratch, runs the suite, exercises each merged story as a user would, tries bad input, and sends one TEST REPORT. It does not fix code.

**Merge-keeper session** (decision 0018): keeps open story pull requests up to date with `main` by merging `main` in (never rebasing or force-pushing), resolves conflicts in shared configuration files, checks CI, and tells the orchestrator when a pull request is READY TO MERGE. It never merges and does not touch story logic. If it pushes a merge commit to your branch while you are still working, pull before you push.

**Bug-fix session** (decision 0021): one at a time, a fresh session per bug, only for issues labelled `type:bug`. Reproduce first, make the smallest fix, add a regression test, then follow steps 6 to 8 of the implementation workflow.

**Message formats** (short, structured):

- **SIGN-OFF REQUEST** `#N`: proposed change, reason, impact on scope, tests and other stories.
- **SIGN-OFF** `#N`: approved, rejected, or sent to Jon, with one line of reasoning.
- **STORY COMPLETE** `#N`: pull request link, summary, test results, measured numbers, review findings and handling, what the tester should look at.
- **BLOCKED** `#N`: what you tried, what failed, what you need.
- **TEST REPORT**: commit tested, machine, per-story result, bugs.
- **BUG REPORT**: title, commit, steps, expected, actual, logs, suspected story.
- **MERGE KEEPER**: per open pull request: head commit, up to date or not, conflicts and how resolved, CI per job, READY TO MERGE or NOT READY with the reason.

## Things that will trip you up

- **Sessions run in a Linux cloud container with no GPU and no display.** You cannot measure a frame rate or see a window. Renderer and shell work must be built so that logic is testable headless, and anything visual or timed is left for Jon's machines and reported as *not verified here*.
- **Jon's machines are an M1 Mac and a Windows desktop with a Radeon RX 6700 XT.** There is no Linux desktop and no integrated-Intel reference laptop (decision 0001). Jon accepts those rows as missing for M0 (decision 0017). Do not claim either is covered.
- **In these sessions only `gh api` (REST) works.** `gh pr`, `gh issue` and GraphQL are refused.
- **The 2560 by 1440 budget is in physical pixels** (decision 0002). HiDPI scaling must not change the measured surface size.
- **The instance cap includes merged blocks** (decision 0004): at most 4,000 buildings plus merged blocks, 200 draw calls.
- **Test repositories are never committed.** They are fetched to a folder outside the repo at the commits in `docs/plan/test-repos.md`.
