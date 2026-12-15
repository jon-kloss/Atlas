# Run sheet for the M1 Mac: M2 interface half (story #459)

Status: **skeleton.** It lists the steps that can be written today (step 7 gained report formats in #476). The interface stories add their own check files under `docs/reports/m2/checks/` and a line in the table at the end. Nothing here has been run on a Mac. The gate page is `GATE.md` in this folder, written by `atlas-bench gate --milestone m2`; rows that read `missing` there are the steps below that have not been done or whose report format does not exist yet.

Run each block from the repository root of a checkout of `main`. Host label `m1-mac` (never the real host name). Close other apps. The first cargo run builds. Timing rows are judged on the Mac only (decision 0001); a container number is never a gate number.

1. Fetch the test repositories at the default history depth, outside the checkout. `linux` is needed only for the index size row.

```
cargo run --release -p atlas-testrepos -- fetch ripgrep tokio django excalidraw --dir $HOME/atlas-test-repos
```

2. Frame benchmark with ribbons on, 1,000,000 buildings, 2560 by 1440, window and offscreen. Needs a display. The report lands in `docs/reports/m2/m1-mac-frame.json`; the gate rows are `frame_ms.window` (3D), `frame_ms.window.2d` and the four caps (`instances.max`, `draw_calls.max`, `labels.max`, `ribbons.max`).

```
cargo run --release -p atlas-bench -- frame --host-label m1-mac --out docs/reports/m2
```

3. The same with each switch off in turn, offscreen. The cost of the ribbon pass is the `no-ribbons` report against the full one (information, no budget).

```
cargo run --release -p atlas-bench -- frame --host-label m1-mac --ablate --mode offscreen --out docs/reports/m2/ablation
```

4. Blast radius, synthetic 100,000-file graph, depth 3. The gate row is `high_in_degree.p99_ms` against 100 ms.

```
cargo run --release -p atlas-bench -- blast-radius --host-label m1-mac --out docs/reports/m2/m1-mac
```

5. Links determinism on ripgrep and django. Compare `dump_blake3` with the cloud-linux reports in `links-determinism/`; the page does this when `repo_head` is equal.

```
cargo run --release -p atlas-bench -- links-determinism --host-label m1-mac --repo $HOME/atlas-test-repos/ripgrep --threads-a 1 --threads-b 4 --out docs/reports/m2/m1-mac
```

```
cargo run --release -p atlas-bench -- links-determinism --host-label m1-mac --repo $HOME/atlas-test-repos/django --threads-a 1 --threads-b 4 --out docs/reports/m2/m1-mac
```

6. Accuracy against SCIP. The accuracy reports in `accuracy/` are ratios from the cloud container and fill their rows from any host. The SCIP index files are made as `accuracy/README.md` describes and are never committed. Re-run only if the resolver changed since the reports (their commit is on each row); the commands are in `docs/reports/m2/README.md` and the AGENTS.md table (`atlas-bench accuracy`).

7. Timings and sizes with a report format (issue #476). Each command writes one JSON report; `gate --milestone m2` reads them from this folder and its sub-folders. Reports from any host other than the Mac fill no row (they show under Information). Never commit a container number under the Mac's label.

   - Cold index with links, peak memory and index size (decision 0041), one report per repository: `index-links` runs the cold index with references and the text index, then the resolve and measure stages, in an empty temporary folder. The gate row "Cold index with links, 10,000 files" takes the report nearest to 10,000 files (django has about 7,000; under 5,000 files is not valid) and names the file count; it also shows peak memory. The row "Index size without the parse cache" needs all four of ripgrep, tokio, django and excalidraw (100 MB ceiling each); a report with 100 MB of source or more (the pinned `linux` checkout, once C symbols and links exist) decides alone against 15% of source. The report holds both sizes: `index_bytes` and `index_bytes_without_parse_cache`, with `parse_cache_bytes` apart.

```
cargo run --release -p atlas-bench -- index-links --host-label m1-mac --repo $HOME/atlas-test-repos/django --out docs/reports/m2/m1-mac
```

     Repeat with `--repo` for ripgrep, tokio and excalidraw (the file name carries the repository). `--cold` is not needed: the store is always new; the operating system's file cache cannot be checked, so reboot or purge it before the run you want to call cold.

   - Warm start: the `open` example opens the folder twice (cold, then warm) with the live index and writes the report. The row judges `warm.ready_ms` against 1 s and is not valid unless the warm open parsed no file. The figure is headless (no window, no frame), so step 8 in the app has the last word.

```
cargo run --release -p atlas-app --example open -- $HOME/atlas-test-repos/django --links --times 2 --cache $HOME/atlas-m2-cache/open-django --report docs/reports/m2/m1-mac/open-django.json --host-label m1-mac
```

   - Save to map with links, on a copy of a repository (150 ms row, 95th percentile of the saves; not valid with `--no-links`; headless, so presenting the frame is not in it):

```
cargo run --release -p atlas-app --example live_update -- $HOME/atlas-test-repos-copy/ripgrep --file crates/core/main.rs --saves 50 --cache $HOME/atlas-m2-cache/live-ripgrep --report docs/reports/m2/m1-mac/live-update-ripgrep.json --host-label m1-mac
```

   - Selection to lit (16 ms), search first results (30 ms) and memory with the webview (800 MB at 100,000 files, 1.8 GB at 1,000,000): no tool measures them yet; the owning stories are in `GATE.md`.

8. Open ripgrep, tokio and django in the app and work through one check file per story, in this order. A check file lists what to do, what should happen, and what to write down. Never paste author names or e-mail addresses from these repositories anywhere.

```
cargo run --release -p atlas-cli -- $HOME/atlas-test-repos/ripgrep
```

| Order | What | Check file | Written by |
| --- | --- | --- | --- |
| 1 | Highways on the map, current after a save | `checks/highways.md` | story 09 |
| 2 | Focus: a selection lights its connections | `checks/focus.md` | story 10 |
| 3 | Pick a ribbon, Connection overview, hover card | `checks/pick-ribbon.md` | story 12 |
| 4 | Each lens, legend, top list | `checks/lenses.md` | stories 13, 15, 16, 17 |
| 5 | Range filter | `checks/range-filter.md` | story 18 |
| 6 | Search: names, `text:`, topics, kept on the map | `checks/search.md` | stories 05, 06 |
| 7 | Each tool: blast radius, path, cycles, unused | `checks/tools.md` | stories 25, 26, 27 |
| 8 | Each tab: Overview, Connections, History | `checks/tabs.md` | stories 22, 23, 24 |
| 9 | First open and the tour, feature introductions | `checks/first-open.md` | stories 29, 30 |
| 10 | SCIP index file for Exact edges | `checks/scip.md` | story 31 |

   A check file that does not exist yet is a step that cannot be run; do not skip it silently, note it.

9. The teaching tasks (decision 0040): validate the kit, then follow `docs/reports/teaching/README.md`.

```
cargo run --release -p atlas-bench -- teaching check --repos $HOME/atlas-test-repos
```

10. Write the page and push it with the new report files.

```
cargo run --release -p atlas-bench -- gate --milestone m2
```

## Not verified here

Every step above. This story ran only the gate parser tests and the page on the container's reports (accuracy, blast radius and links determinism, all `cloud-linux`).
