# Run sheet for the M1 Mac: M2 interface half (story #459)

Status: **skeleton.** It lists the steps that can be written today. The interface stories add their own check files under `docs/reports/m2/checks/` and a line in the table at the end. Nothing here has been run on a Mac. The gate page is `GATE.md` in this folder, written by `atlas-bench gate --milestone m2`; rows that read `missing` there are the steps below that have not been done or whose report format does not exist yet.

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

7. Timings that have no report format yet. Run them, write the numbers in the pull request that merges the report, and note the machine. Each row becomes a gate row when a story gives it a report.

   - Cold index with links, nearest repository to 10,000 files (django has about 7,000 files; say the file count with the result). Open timing prints `links_ms` and `measured_ms`:

```
cargo run --release -p atlas-app --example open -- $HOME/atlas-test-repos/django --links --cache $HOME/atlas-m2-cache/open-django
```

   - Save to map with links, on a copy of a repository (150 ms row):

```
cargo run --release -p atlas-app --example live_update -- $HOME/atlas-test-repos-copy/ripgrep --file crates/core/main.rs --saves 50 --cache $HOME/atlas-m2-cache/live-ripgrep
```

   - Warm start: run the open command above a second time; `ready_ms` of the warm run is the window-to-map part. The 1 second row needs the app window (step 8).
   - Selection to lit (16 ms), search first results (30 ms) and memory with the webview (800 MB at 100,000 files, 1.8 GB at 1,000,000): no tool measures them yet; the owning stories are in `GATE.md`.
   - Index size by decision 0041, on the pinned `linux` checkout once C symbols and links exist, otherwise on the four repositories (absolute ceiling of 100 MB below 100 MB of source). Both figures, with and without the parse cache: `index_bytes` and `index_bytes_without_parse_cache` of

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/django --links --json --quiet --rebuild --cache-dir $HOME/atlas-m2-cache/django
```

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
