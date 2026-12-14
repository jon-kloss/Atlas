# M2 back-end report (story #317)

Numbers only. Where a number is next to a target, the target is quoted; whether the milestone gate is met is not decided here (decision 0001: gate rows come from Jon's machines; accuracy is machine independent). Everything below was measured on one machine, on the commit of this branch (`main` at 413596c plus this story).

**Machine** (host label `cloud-linux`): cloud container, Intel Xeon 2.30 GHz, 4 cores, 15.7 GB RAM, Linux, no GPU. Worker threads: 3 (cores minus one) unless a row says otherwise. Single runs, no repeats, unless a row says otherwise. Test repositories at their pins, history depth 2500 (`excalidraw` and `django` are incomplete at that depth: the history walk says `complete: false`).

## 1. What each repository gives

`atlas index <repo> --links --history --blame --json --cache-dir <fresh>` (stage names are the report's own). Unresolved share is references with no definition found, of all references read; "resolved or better" is the CLI's share of references that gave an edge at Resolved or Exact; the rest are Likely, Possible, or to code outside the repository.

| | ripgrep | tokio | excalidraw | django |
| --- | --- | --- | --- | --- |
| Files / symbols | 231 / 3,557 | 886 / 9,583 | 1,116 / 3,656 | 7,016 / 45,426 |
| Source bytes | 3,359,167 | 6,385,819 | 52,757,233 | 45,728,532 |
| References read / imports read | 27,113 / 1,167 | 70,984 / 7,306 | 42,186 / 4,106 | 202,359 / 12,074 |
| Edges / sites | 12,036 / 20,891 | 36,109 / 48,616 | 15,934 / 27,065 | 147,725 / 200,354 |
| References by the confidence of the answering step: Resolved / Likely / Possible / Exact | 10,948 / 2,690 / 2,674 / 0 (references) | 13,708 / 4,746 / 7,491 / 0 | 18,872 / 2,105 / 1,184 / 0 | 61,733 / 22,715 / 24,723 / 0 |
| Unresolved references | 5,013 (18.5%) | 12,619 (17.8%) | 9,788 (23.2%) | 40,707 (20.1%) |
| Resolved or better | 40.4% | 19.3% | 44.7% | 30.5% |
| Cycles / hubs / unused files / unused symbols | 7 / 0 / 0 / 23 | 11 / 5 / 0 / 243 | 2 / 12 / 27 / 446 | 7 / 0 / 18 / 310 |

The confidence row is the CLI's `by_confidence` (references, not stored edges). Stored edges by kind and confidence (from the dump):

| Stored edges | ripgrep | tokio | excalidraw | django |
| --- | --- | --- | --- | --- |
| Imports Resolved / Likely | 286 / 0 | 1,358 / 222 | 3,060 / 20 | 9,936 / 0 |
| Calls Resolved / Likely / Possible | 4,860 / 641 / 3,350 | 5,913 / 3,000 / 19,727 | 5,890 / 878 / 1,773 | 39,637 / 16,282 / 72,504 |
| UsesType Resolved / Likely / Possible | 2,308 / 5 / 566 | 4,102 / 414 / 1,158 | 4,182 / 103 / 19 | 9 / 0 / 0 |
| Inherits Resolved / Likely / Possible | 18 / 2 / 0 | 178 / 37 / 0 | 9 / 0 / 0 | 9,341 / 3 / 13 |

Goldens: `testdata/golden/{ripgrep,tokio,excalidraw,django}.*` rewritten with links; `atlas index <repo> --links --check-golden <name>` exits 0 on each, run twice. Read-through: `golden-edge-review.md` (130 sites by hand; no wrong edge among the 30 calls sampled at Resolved; findings listed there).

## 2. Cold index, by stage

Seconds, from the same runs (`--json`). `files ready` and `history (first commits)` overlap the parse; `total` is the cold index stage (walk, files, symbols, references, text index, first-commit times). Resolve stage, measure stage, git history walk and blame run after it.

| Seconds | ripgrep | tokio | excalidraw | django |
| --- | --- | --- | --- | --- |
| Walk | 0.007 | 0.010 | 0.034 | 0.107 |
| Parse (symbols, references, text) | 0.461 | 1.002 | 0.736 | 2.673 |
| First-commit times (in the cold stage) | 0.302 | 0.565 | 0.479 | 0.730 |
| **Cold index total** | 0.477 | 1.035 | 0.763 | 2.801 |
| Resolve stage (read / resolve / write inside it) | 0.261 (0.010 / 0.020 / 0.028) | 0.424 (0.035 / 0.050 / 0.091) | 0.292 (0.017 / 0.016 / 0.049) | 1.190 (0.142 / 0.216 / 0.464) |
| Measure stage | 0.010 | 0.036 | 0.015 | 0.089 |
| History walk (commits) | 0.30 (2,317) | 0.76 (4,621) | 1.62 (2,500) | 0.79 (2,500) |
| Blame | 0.39 | 7.63 | 9.51 | 61.35 |
| Cold index + resolve stage (the measure stage may be inside the resolve stage's total; not separated) | 0.74 | 1.46 | 1.06 | 3.99 |
| Peak memory, cold index / resolve stage (MiB, `index` example) | 59.9 / 57.9 | 79.4 / 68.7 | 86.8 / 60.9 | 131.8 / 130.2 |

The text index (full-text) is filled during the parse and is not timed apart. Blame is a separate background step in the app; `django` took 61 s here in the JSON run and 46.9 s in the `history` example run (one sample each; the machine was otherwise idle).

SDD 19 rows these relate to: "Cold index, 10,000 files: under 5 seconds to full symbols and connections". The largest repository here has 7,016 files; it takes 4.0 s from nothing to symbols plus connections (without blame). That is not a measurement at 10,000, 100,000 or 1,000,000 files; **not measured**: those sizes (no pinned test repository has resolvers beyond 7,016 files; `linux` is C and has no references until M3). The 100,000-file rows below are synthetic.

## 3. Index on disk (decision 0041)

Decision 0041: the parse cache does not count; the 15% of source applies from 100 MB of source; below that the budget is an absolute ceiling of 100 MB of index. All four repositories are below 100 MB of source, so the ceiling applies. Both figures are printed. The store here holds every stage: links, measures, text index, history and blame.

| | ripgrep | tokio | excalidraw | django |
| --- | --- | --- | --- | --- |
| Source bytes | 3,359,167 | 6,385,819 | 52,757,233 | 45,728,532 |
| Index file | 2,502,656 (74.5%) | 7,860,224 (123.1%) | 4,657,152 (8.8%) | 27,381,760 (59.9%) |
| **Index without the parse cache** | **2,011,136 (59.9%)** | **5,767,168 (90.3%)** | **3,694,592 (7.0%)** | **22,085,632 (48.3%)** |
| Parse cache (not counted) | 491,520 | 2,093,056 | 962,560 | 5,296,128 |
| Link tables (edge, edge_dst, edge_site, ref_name, ref_name_file) | 872,448 (26.0%) | 2,568,192 (40.2%) | 1,339,392 (2.5%) | 9,142,272 (20.0%) |
| Text index | 454,656 (13.5%) | 1,204,224 (18.9%) | 876,544 (1.7%) | 4,546,560 (9.9%) |
| History, author and blame tables (growth of the store, `history` example) | +5.97% | +12.38% | +1.34% | +2.67% |

Against the 100 MB ceiling: all four are under it (largest: django, 22.1 MB without the parse cache). Against the 15% of source, which decision 0041 applies only from 100 MB of source and judges on `linux`: ripgrep (59.9%), tokio (90.3%) and django (48.3%) are over 15%, excalidraw (7.0%) is under; **not measured**: `linux` (the row that carries the judgement; C has no symbols or links yet).

## 4. Accuracy against SCIP (SDD 18.3)

Targets (SDD 18.3, tier 1, edges marked Resolved or better): imports 99% precision and 99% recall; calls 90% precision and 80% recall. Definition used: the harness's default (open questions Q6 to Q8 are not ruled in this report); "not comparable" are edges where one end is not an in-repository symbol or file the other tool also saw. How the index files were made, and two deviations that must be read first (Rust build scripts, an excalidraw harness refusal): `accuracy/README.md`. Reports: `accuracy/*.json`, miss lists beside them.

| | imports precision | imports recall | calls precision | calls recall | truth edges (imports / calls) | not comparable, truth / Atlas (imports; calls) |
| --- | --- | --- | --- | --- | --- | --- |
| ripgrep (Rust, rust-analyzer 1.97.0) | 96.8% | 92.2% | 99.2% | 78.1% | 296 / 5,889 | 0 / 4; 0 / 233 |
| excalidraw (TypeScript; **measured with an uncommitted harness patch; its JSON says name_check 1.0 and cannot be reproduced from this commit**, see accuracy/README.md) | 99.9% | 89.9% | 99.9% | 82.5% | 3,375 / 6,680 | 0 / 36; 174 / 402 |
| django (Python, scip-python 0.6.8) | 96.5% | 82.1% | 99.3% | 39.4% | 11,676 / 41,186 | 0 / 0; 0 / 23,813 |
| tokio (Rust) | **not measured**: no safe way to run the Rust indexer with build scripts and proc macros off | | | | | |

**Rows that miss an SDD 18.3 target:**
- imports precision (target 99%): ripgrep 96.8%, django 96.5%; excalidraw passes (99.9%).
- imports recall (target 99%): ripgrep 92.2%, excalidraw 89.9%, django 82.1%.
- calls recall (target 80%): ripgrep 78.1%, django 39.4%; excalidraw passes (82.5%).
- calls precision (target 90%): all three measured pass (99.2%, 99.9%, 99.3%).

Other thresholds, same reports: at Resolved or better plus Likely, calls precision / recall are 93.8% / 84.1% (ripgrep), 94.3% / 89.9% (excalidraw), 77.0% / 60.4% (django); including Possible they are 65.1% / 95.3%, 76.4% / 93.1% and 27.7% / 70.0%. Callable mapping (SCIP function definitions that map to an Atlas symbol): ripgrep 78.0%, excalidraw 95.1%, django 100%. Python in this index has no import role and no symbol kinds (spike #307): imports are derived by the harness.

## 5. Blast radius (`atlas-bench blast-radius`)

Budget (SDD 19): depth 3, 100,000 files, under 100 ms. The gate row is the p99 of the high in-degree group; judged on the M1 Mac only (decision 0001); the row below is from this container.

| Graph | files | edges | p99, high in-degree (ms) | p99, random (ms) | max, high in-degree (ms) |
| --- | --- | --- | --- | --- | --- |
| Synthetic, seeded, depth 3 | 100,000 | 546,068 | 0.804 | 0.031 | 1.232 |
| ripgrep (store) | 231 | 845 | 0.003 | 0.002 | 0.017 |
| tokio (store) | 886 | 10,441 | 0.020 | 0.021 | 0.055 |
| excalidraw (store) | 1,116 | 6,296 | 0.024 | 0.025 | 0.067 |
| django (store) | 7,016 | 33,613 | 0.124 | 0.064 | 0.158 |

Reports: `blast-radius/`. The synthetic graph is not a real 100,000-file repository (open question Q16): **not measured**: a real 100,000-file graph.

## 6. Update timings with links (`links_update` tests)

SDD 19: "Update after a file save: map reflects it within 150 ms"; "Branch switch, 1,000 changed files: under 3 seconds". Synthetic repositories unless named. "Link part" is the re-resolution inside `apply_batch`.

| Measure | Result | Target |
| --- | --- | --- |
| 10,000 files, 200 saves of a 300-line file, `apply_batch` with links | median 67.5 ms, p95 73.9 ms (link part median 62.0 ms) | 150 ms |
| 100,000 files, same | median 810.8 ms, p95 1,119.5 ms (link part median 805.3 ms) | 150 ms: **missed** |
| 10,000 files: rename of a function used by 999 files | save 130 ms, 1,000 files deferred, background pass done at 301 ms | |
| 100,000 files: same | save 931 ms, background pass done at 2,242 ms | |
| 10,000 files, 1,000-file branch switch | update 392 ms, links complete after 1,007 ms | 3 s |
| Open with links, first open / reopen (links complete after), ripgrep | 0.97 s / 0.44 s | |
| tokio | 1.56 s / 0.60 s | |
| excalidraw | 1.26 s / 0.56 s | |
| django | 3.65 s / 1.39 s | |
| Body-only save, link part median (20 saves): ripgrep / tokio / excalidraw not run / django | 3.6 ms / 18.8 ms / n.a. / 35.3 ms | 150 ms |
| Peak resident memory of the test process after opening (ripgrep / tokio / excalidraw / django) | 71 / 100 / 93 / 164 MB | |
| Resolver state held at 10,000 / 100,000 files (synthetic) | 15.4 MB / 147.4 MB | |
| Open with links and full background relink, 100,000 files (synthetic) | open 13.9 s, relink done after 35.3 s; 10,000 files: 1.7 s and 2.7 s | |

The 150 ms row is "map reflects it": the numbers above are the time to the end of `apply_batch`, which includes the link part; whether the app puts links on that path is a decision of the interface stories. Body-only saves on the real repositories (all well under 150 ms) were measured on the repository's first Rust or Python file in path order, 20 saves, so they are a small sample. Excalidraw's body-only save was not printed by the run (the test picks only `.rs` and `.py` files and excalidraw has none): **not measured**.

### 6.1 Resolver state kept between updates (story #410)

Cloud container, 4 threads, `measure_link_updates`; "before" is `main` at dbb685c run on the same container in the same session. The symbol table and the language resolvers' prepared state are now kept between updates while every file an update wrote reads the same to them once line numbers are ranked (a save inside a body, lines added or not); any other save builds them again.

| Measure | Before | After |
| --- | --- | --- |
| 100,000 files, 200 saves of a 300-line file: link part median / p95 | 943.6 / 1,055.3 ms | 0.5 / 0.7 ms |
| same, `apply_batch` median / p95 | 952.2 / 1,067.5 ms | 8.0 / 10.3 ms |
| 100,000 files, 200 saves that also move lines: link part median / p95; `apply_batch` | not run | 0.9 / 1.2 ms; 9.7 / 13.7 ms |
| 10,000 files, 200 saves: link part median / p95; `apply_batch` | 62.0 ms (section 6, earlier run) | 0.6 / 0.8 ms; 7.3 / 9.6 ms |
| 10,000 files, saves that also move lines | not run | 0.9 / 1.2 ms; 9.6 / 12.1 ms |
| 100,000 files, rename of a function used by 999 files (a structural save: state built again): save, link part, background done | 1,144 ms, 1,036 ms, 2,549 ms | 1,197 ms, 1,116 ms, 1,417 ms |
| 10,000 files, same | (section 6: 130 ms, 301 ms) | 207 ms (link part 168 ms), 340 ms |
| Building the state at 100,000 files (instrumented, per save): symbol table, prepare | 300-340 ms, 430-490 ms | unchanged |
| Resolver state counted (`state_bytes`), 100,000 files | 152.2 MB | 174.0 MB |
| Peak resident memory of the test process, 100,000 files | 984 MB | 768 MB |

- The 100 ms goal of #410 holds for saves that keep the state: 0.5 ms median at 100,000 files. A structural save (a symbol, import, binding or module span changed, a file added, removed or moved) builds the state again: about 1.1 s at 100,000 files, as before. A follow-up would patch the state for those.
- The rebuild was not made faster. Grouping the symbol table without a sort was tried: 508 ms to 475 ms on the 1,000,000-symbol `atlas-resolve` measure (7%); the change was dropped.
- Seeded edits (200 per repository, `ATLAS_EDIT_REPOS=ripgrep,django`, every resolve on a kept state compared with a fresh build): ripgrep 116 batches, state kept in 1, built again in 105, full relink in 10; django 115 batches: kept in 2, built again in 99, full relink in 10. Those edits splice, cut, add, delete and rename files, so almost all are structural. The added `seeded_line_edits_...` test (blank or comment lines added at random places): ripgrep kept in 106 of 106 updates, django in 104 (one batch resolved nothing), none built again; 396 resolves checked, no difference; both end equal to the cold index.
- `links_random_edits_ten_minutes` (982 edits, check on) passed; `links-determinism` on ripgrep at 1 and 4 threads gave equal dumps.
- Memory: `state_bytes` now also counts the kept snapshot's rows and pointers, the old inputs of files edited since the last build and the symbol table; the prepared resolvers' heap is not counted. The peak fell because a save no longer builds a second table and prepared state beside the held inputs. 1,000,000 files: not measured.

### 6.2 Structural saves patched into the kept state (story #416)

Cloud container (Intel Xeon at 2.10 GHz, 4 cores), `measure_link_updates`; "before" is section 6.1 and the instrumented runs of the sign-off request on the same container. The symbol table and the language resolvers' states now own their data (names, files and symbols by index; nothing borrowed from the inputs), so a file whose symbols, imports or flags changed is patched in: the table per file, and each language's state in place where it can (`LangState::update`) or built again alone. Every update and background step resolves on a repository view built from the inputs of the moment.

| Measure | Before | After |
| --- | --- | --- |
| 100,000 files, 100 structural saves of a 300-line file (a function renamed and one added, a `use` added or removed): link part median / p95 | about 1,100-1,260 ms (state built again) | 49.2 / 55.0 ms (state patched in 42.0 ms median; patched in 100 of 100, no state built again) |
| same, `apply_batch` median / p95 | not run | 99.0 / 109.1 ms |
| 10,000 files, same: link part median / p95; `apply_batch` | not run | 6.3 / 7.8 ms; 44.4 / 51.3 ms |
| 100,000 files, rename of a function used by 999 files: save, link part, background done | 1,197 ms, 1,116 ms, 1,417 ms | 279 ms, 155 ms, 498 ms |
| 10,000 files, same | 207 ms (link part 168 ms), 340 ms | 148 ms (link part 77 ms), 278 ms |
| 100,000 files, 200 body saves: link part median / p95; `apply_batch` | 0.5 / 0.7 ms; 8.0 / 10.3 ms | 3.4 / 4.5 ms; 10.3 / 12.9 ms |
| 100,000 files, 200 saves that move lines | 0.9 / 1.2 ms; 9.7 / 13.7 ms | 3.5 / 4.2 ms; 11.2 / 13.1 ms |
| 100,000 files, a file added with its `mod` line (falls back: state built again) | not run | `apply_batch` 1,618 ms, link part 1,275 ms (state built in 984 ms): **over the 100 ms goal** |
| Resolver state counted (`state_bytes`), 100,000 files | 174.0 MB (`main` this session) | 172.9 MB; 173.6 MB after the 100 structural saves |
| Peak resident memory of the test process, 100,000 files, before any rebuild | 758 MB (`main` this session) | 775 MB; 993 MB once the added file built the state again (section 6.1 reported 984 MB when every structural save rebuilt) |
| Symbol table at 1,000,000 symbols (`atlas-resolve --test measure`): build, bytes per symbol | 531 ms, 23.4 | 538 ms, 29.0 |

Cold index with links, `main` against this branch, same container, 3 runs each alternated, 4 threads, fresh cache (`atlas index <repo> --links --json`): resolve stage median, links stage total median, peak resident; edges equal.

| | `main` | this branch |
| --- | --- | --- |
| ripgrep | 26 ms, 412 ms, 69-71 MB | 24 ms, 412 ms, 70 MB |
| tokio | 56 ms, 647 ms, 86-90 MB | 54 ms, 645 ms, 86-91 MB |
| django | 298 ms, 1,791 ms, 169-170 MB | 305 ms, 1,800 ms, 168-177 MB |
| excalidraw | 25 ms, 463 ms, 108-111 MB | 23 ms, 461 ms, 110-111 MB |

Within run-to-run noise on all four, including django, where Python's per-file tables now own their names.

Split of the rebuild at 100,000 synthetic files, measured for the sign-off (instrumented build, not committed): symbol table 311-325 ms; Rust crates 25 ms, module tree 466-519 ms (allocation work, about 5 us per file), type graph 31 ms, returns 3.5 ms; Python and TypeScript under 12 ms (no files). On the test repositories a full rebuild costs ripgrep 5 ms, tokio 17-19 ms, excalidraw 10 ms and django 126-139 ms (Python types 97-103 ms).

What is patched and what falls back:

- The symbol table: always patched per changed file (it owns its names; runs a patch leaves behind are compacted when they pass the live size).
- Rust: crates kept; each changed file's modules replayed (items, `use` leaves, globs, impl-only types) when its place in the tree is the same: the same `mod x;` declarations held by the same modules, and the same inline modules made in the same order (checked by the replay, which must make and drop no module); the impls index and return types patched per file; the type graph built again (about 31 ms at 100,000 files). A changed place builds the Rust state again (`states_rebuilt`).
- Python: per-file tables patched, module index kept, types built again (on django that is most of the rebuild).
- TypeScript and JavaScript: per-file specifiers and exports patched, configs and packages kept, types built again.
- A state none of the changed files' languages feeds is kept as it is.
- The whole state is built again when a file is added, removed or moved, its path, language or unit changes, more than 256 files changed since the last build (`PATCH_FILES`), or a full relink was queued (manifests, containers, over 2,000 files).

Proof:

- The #410 check (`ATLAS_LINK_CHECK`, always on in the edit tests) now also compares the kept or patched state with a fresh build by equality (`Kept::same`: every name's definitions, every file's exports, each language state's lookups), before every resolve on it is compared too.
- `cargo test -p atlas-resolve --test patch`: 150 seeded batches on each fixture (lines spliced, a file cut, a function added, a symbol renamed, lines deleted or doubled, an import or `mod` copied in, an inline module added); each patched table and state equals a fresh one and every file resolves the same. rust_ws: Rust updated in place in 87 batches, built again in 63; py_pkg and ts_mono: updated in place in all 150. Two deliberate faults (the impls patch skipped; the replay's module order check dropped) and one in TypeScript (exports not patched) each failed the test. The ignored variant on the test repositories (200 batches each, changed files and a sample resolved): Rust in place in 125 on ripgrep and 139 on tokio (the rest built again), Python in place in all 204 state updates on django, TypeScript in all 200 on excalidraw; all equal.
- Seeded structural edits (`seeded_edits_...`, 200 per repository, check on): ripgrep 116 batches, kept or patched in 39 (38 patched, 13 language states built again), built again in 67, full relink in 10; tokio 38 (38), 67, 7; django 37 (35), 64, 10; excalidraw 38 (38), 75, 1. The rest add, delete or rename files. All four end equal to the cold index; no check failed. Seeded line edits: kept in every update on all four, all equal.
- `links_random_edits_ten_minutes` (871 edits, check on) passed; `atlas index --links --check-golden` passed for ripgrep, tokio, django and excalidraw; `links-determinism` on ripgrep at 1 and 4 threads gave equal dumps, equal to the golden digest.

Notes:

- The 100 ms goal holds for content-only structural saves at 100,000 synthetic files: 49.2 ms median. Saves that add, remove or move a file still build the state again: a file added at 100,000 files takes 1,275 ms in the link part, over the goal.
- Nothing a resolve gives depends on a map's iteration order: the table's patches apply names in sorted order and the states' maps are only looked up.
- Body saves now pay about 3 ms at 100,000 files for the repository view built per resolve (they were 0.5 ms); still far under the budget.
- The rest of `apply_batch` for a structural save at 100,000 files (about 50 ms) is the index update, not the link part.
- Python types and the Rust and TypeScript type graphs are built again on each patch; patching them is a possible follow-up (django's Python types are about 100 ms).
- Not measured: 1,000,000 files; the M1 Mac (Jon's machines).

### 6.3 Files added, deleted and renamed patched into the kept state (story #418)

Cloud container (Intel Xeon at 2.10 GHz, 4 cores), `measure_link_updates`, which now adds, renames and deletes 10 files each with their `mod` lines; "before" is `main` at cf4d9c8 run with the same measure on the same container in the same session. A change of the file list no longer drops the kept symbol table and language states: file indexes stay positions in path order, and the change is a monotone map from the old list to the new one (`FileMap`). The table moves its runs and patches the files that come, go or change; each language state moves or patches what it holds per file (`LangState::update_files`) or is built again alone, counted.

| Measure | Before | After |
| --- | --- | --- |
| 100,000 files, 10 files added with their `mod` lines: link part median / max | 1,012.6 / 1,133.8 ms (plan 242.0, state built 741.8) | 84.0 / 96.4 ms (plan 13.0, state patched 56.6, resolve 5.3; built again 0 of 10) |
| same, renamed (the `mod` line changed) | 948.6 / 994.8 ms | 80.8 / 83.6 ms (plan 15.5, patched 56.0, resolve 5.2) |
| same, deleted (the `mod` line removed) | 992.5 / 1,255.0 ms | 82.0 / 90.4 ms (plan 14.4, patched 53.8, resolve 4.6) |
| 100,000 files, `apply_batch` for those (add / rename / delete median) | 1,285 / 1,201 / 1,317 ms | 350 / 345 / 352 ms |
| 10,000 files, add / rename / delete: link part median | not run | 8.2 / 6.8 / 6.9 ms |
| 100,000 files, rename of a function used by 999 files: save, link part, background done | 272 ms, 182 ms, 521 ms | 249 ms, 163 ms, 455 ms |
| Second run, on the final head (after merging #419 and the review fixes): add / rename / delete link part median / max | | 93.3 / 124.8, 87.2 / 96.5, 85.1 / 90.5 ms (structural saves in the same run 53.2 ms median against 49.9 in the first: the container was slower) |
| Inputs held between updates (`held state`), 100,000 files | 172.9 MB | 176.9 MB |
| Peak resident memory of the test process, 100,000 files | 1,065 MB (every add, rename and delete built the state again) | 856 MB |

Saves that keep the file list, `main` against this branch, the same measure run alternately twice (the second pair, the first branch run having shared the machine with a build), 100,000 files, link part median / p95: body saves 3.5 / 4.5 against 3.4 / 4.7 ms; saves that move lines 4.0 / 5.6 against 3.5 / 5.0 ms; structural saves 50.8 / 59.4 against 51.7 / 62.3 ms. Not worse.

Split of the 100,000-file add, measured for the sign-off request and after (instrumented builds, not committed): before, the plan step spent about 185 to 206 ms dropping the kept state and about 40 ms scanning every file's imports for the added path's segments; after, the plan is about 13 ms (the rows moved in place, about 5 ms; the segment scan about 2.5 ms with a per-file filter of import words, made once per held input). The patch is about 55 ms: the old and new views and the map about 9 ms, the table 1.5 ms, Rust about 40 ms of which the type graph built again is 31 to 34 ms (as in 6.2), Python and TypeScript about 3 ms each. The rest of `apply_batch` (about 265 ms) is the index update of a file add at 100,000 files, not the link part.

What is patched in place and what falls back:

- The table: removed files' definitions dropped, every other definition moved to its file's new index (runs stay sorted, the move is monotone), added and changed files patched as in 6.2.
- Rust: kept in place when no file that comes or goes has the shape of a crate root (a path a target is looked for at, or an automatic target such as `tests/x.rs` or `src/bin/x/main.rs`). A removed file whose modules are declared children or detached roots, not inferred, with no other file's module under them, no module inferred under the file and no `x/mod.rs` taking over an `x.rs`'s `mod x;`, is unlinked. An added file is put in when exactly one module's `mod x;` finds it (not an inferred module, no child of that name yet), or, when none does, as a detached module if no rule infers it, or nowhere when it is in no package; its own `mod` lines must find no file. A changed file is replayed as in 6.2, and its `mod` lines may now differ by lines that find nothing, find an added file, or named a removed one. Everything else (an inferred module, a `mod` that now finds an existing file, a file two modules declare, a crate root) builds the Rust state again, counted in `states_rebuilt`. A patched tree appends the modules it makes and leaves those it takes out unlinked, so module numbers differ from a fresh build; lookups never depend on them (the check compares trees structurally, module to module from the crate roots and each file's modules).
- Python: the module index moved, or built again from the paths when a Python file comes or goes (the pyproject source folders are kept from the first read); per-file tables moved (now boxed, so a list that is mostly not Python moves cheaply); types built again.
- TypeScript and JavaScript: configs and packages kept (they come from manifests and units, whose changes relink everything); every specifier resolved again against the new file list, since any of them may now reach an added file or lose a removed one; exports, the survey and types made again.
- A file whose language or unit changes, more than 256 files changed or reshaped since the last build (`PATCH_FILES`), and full relinks build the whole state again as before.

Proof:

- The link check (`ATLAS_LINK_CHECK`, on in the edit tests) compares the patched state with a fresh build and every resolve on it, as in 6.2.
- `cargo test -p atlas-resolve --test patch`: 150 seeded batches per fixture that add, delete and rename files (Rust ones with their `mod` lines half the time) and edit others; each patched table and state equals a fresh one and every file resolves the same. rust_ws: Rust file-list batches in place in 20 of 132 (the fixture's added files mostly fall under a library's folder, where a rule infers them); py_pkg and ts_mono in place in 150 of 150. A scenario test covers each Rust case: declared add, delete and rename, an unpackaged and a detached add, a detached delete in place; an inferred add, `x/mod.rs` taking over, a file two modules declare, a dropped `mod` line and an added file claiming a detached one built again. Seven deliberate faults (no `x/mod.rs` check; the first of several owners taken; removed files' definitions kept in the table; the Python index not rebuilt on an add; TypeScript specifiers of unchanged files moved instead of resolved again; a dropped `mod` line with a live child allowed; an added file's own `mod` lines not checked) each failed a test. The ignored variant on the test repositories (100 batches each, every file resolved): ripgrep Rust batches in place 28 of 88, tokio 16 of 86, django and excalidraw 100 of 100; all equal.
- Seeded edits (`seeded_edits_...`, 200 per repository, check on): state kept or patched in ripgrep 106 updates (105 patched, 41 language states built again), built again in 0, full relink 10; tokio 104 (104, 61), 1, 7; django 101 (99, 0), 0, 10; excalidraw 113 (113, 0), 0, 1 (6.2: built again in 67, 67, 64 and 75). All four end equal to the cold index; no check failed. Seeded line edits: kept in every update on all four, all equal.
- Per language on the seeded runs of the final head (patches that touched each state: updated in place / built again; a change of the file list touches every state): ripgrep Rust 64 / 41, Python 67 / 0, TypeScript 67 / 0; tokio Rust 43 / 61, Python 66 / 0, TypeScript 66 / 0; django Python 99 / 0, Rust 64 / 0, TypeScript 65 / 0; excalidraw TypeScript 113 / 0, Rust 75 / 0, Python 75 / 0. Whole state built again: 0, 1, 0, 0; full relinks 10, 7, 10, 1. All four equal to the cold index.
- Tree equality: three more deliberate faults (a module given a wrong parent, a child left out, an unlinked module still reachable from its parent) each failed the scenario test at the state comparison. A sequence test adds, deletes, adds, renames and deletes one file on one kept state, each step equal to a fresh build. Unlinked modules (and their impl-only types) are counted; past a quarter of their list and over 4,096 the Rust state is built again.
- Review of the pull request: a target path naming a file of another language (`build = "gen.py"`) deleted made the update panic; the crate-root check now looks at every file that comes or goes, and moving the crates returns false on a lost root (scenario test added). Removed files' inputs no longer wait for the next resolve past `PATCH_FILES`: the plan drops the state at once.
- `links_random_edits_ten_minutes` (878 edits, check on) passed; `atlas index --links --check-golden` passed for ripgrep, tokio, django and excalidraw; `links-determinism` on ripgrep at 1 and 4 threads gave equal dumps, equal to the golden digest.

Cold index with links, `main` against this branch, same container, 3 runs each alternated, 4 threads, fresh cache (`atlas index <repo> --links --json`): resolve stage median, links stage total median, peak resident; edges equal.

| | `main` | this branch |
| --- | --- | --- |
| ripgrep | 25 ms, 403 ms, 70-73 MB | 21 ms, 421 ms, 69-73 MB |
| tokio | 55 ms, 641 ms, 85-90 MB | 57 ms, 679 ms, 85-86 MB |
| django | 279 ms, 1,799 ms, 166-172 MB | 262 ms, 1,666 ms, 161-170 MB |
| excalidraw | 22 ms, 447 ms, 109-111 MB | 22 ms, 447 ms, 107-111 MB |

Within run-to-run noise on all four.

Notes:

- The 100 ms goal holds for the median of a one-file add, rename and delete with its `mod` line at 100,000 synthetic files: 80.8 to 84.0 ms in the first run, 85.1 to 93.3 ms in the second; single adds reached 96.4 and 124.8 ms (max of 10), so the tail is not under 100 ms on this container.
- The synthetic repository is Rust only and its adds are declared; real repositories add files a rule infers or into test and binary folders more often, and those still build the Rust state again (ripgrep and tokio above). Building it on several threads, and patching the type graph, were not done: a per-file type graph tried for this measured slower on one thread (45 ms against 31 ms) and was dropped.
- `apply_batch` for a file add at 100,000 files is still about 350 ms; the 265 ms outside the link part is the index update, outside this story.
- Not measured: 1,000,000 files; the M1 Mac (Jon's machines).

## 7. Queries and search

Wall time of the whole process (start, load the graph from the stored index, answer, print), from `atlas query` on the stores of section 1, in ms (two runs of blast radius at depth 3 on one file each: the second is listed after the slash):

| `atlas query` | ripgrep | tokio | excalidraw | django |
| --- | --- | --- | --- | --- |
| `blast-radius <file> --depth 3` | 9 / 7 | 17 / 16 | 12 / 12 | 73 / 72 |
| `cycles` | 8 | 15 | 11 | 64 |
| `unused` | 5 | 6 | 6 | 15 |
| `landmarks` | 5 | 5 | 4 | 9 |

Search, from the examples (SDD 19: "First results within 30 ms of a keystroke"):

| | tokio | django |
| --- | --- | --- |
| Name search (`search_names`, query `mutex` / `queryset`), in-memory index | 0.03 ms (index build 10.1 ms, 0.6 MB) | 0.10 ms (index build 51.9 ms, 3.8 MB) |
| Full-text search (`search_text`, query `runtime` / `queryset`), 5 hits | 1.06 ms in the store, 1.17 ms with lines | 1.20 ms in the store, 1.82 ms with lines |
| Topic search, whole (`search_topic`, mean of 5 runs, max in brackets) | 30.6 ms (216.7) | 41.6 ms (227.8) |

Topic search is over 30 ms in its mean on both (30.6 ms tokio, 41.6 ms django) and on the first run (216.7 and 227.8 ms, with the `imports` step reading 264 and 155 candidate files from the parse cache). The row is "first results within 30 ms of a keystroke"; topic search is not the keystroke path in M2 (name search and full-text search are).

## 8. Determinism

`atlas-bench links-determinism --host-label cloud-linux --repo <path> --threads-a 1 --threads-b 4` (new suite): two cold indexes with links and measures in separate empty cache folders, BLAKE3 of the canonical dump compared. Reports: `links-determinism/`. All four: equal at 1 and 4 threads. `dump_blake3` of each equals the `digest` of the committed golden (`ripgrep` d8e9cd9f5cfb5…, `tokio` 7df25c0d97dee…, `excalidraw` 97e4e13428354…, `django` 5718c57796592…). Cross-system equality (Jon's Mac) is **not verified here**: see `README.md`.

Incremental equals cold, 200 seeded edits through `IndexSession::apply_batch` with links on (ignored test `seeded_edits_match_the_cold_index_on_test_repositories`, seeded, each tenth batch and the end state compared with a cold index plus resolve stage):

| Repository | Result |
| --- | --- |
| ripgrep | 200 edits in 116 batches: every compared step equal to the cold index; end state equal to a cold index of the same tree, compared without node ids, aliases and first-commit times |
| django | 200 edits in 115 batches: same |

What is compared: every tenth batch strictly against the cold index plus resolve stage on the store as it was just before (full dump, name index, in-memory edges). The end state is compared against the same on the store as it was before the first edit; because files renamed across batches keep their id, aliases and first-commit time in the incremental index and get new ones in a cold run, that comparison replaces each node id by its kind, path, name and lines, drops alias rows and first-commit times, and sorts the lines. Everything else (edges, sites, other metrics, name index) is compared. The first run on ripgrep failed at batch 102 with `Invalid("edge source ... is not in the store")`; that was bug #393, fixed by PR #396, and this run is on `main` with it.

## 9. What misses a target or budget, in one list

- SDD 18.3 imports precision 99%: ripgrep 96.8%, django 96.5%.
- SDD 18.3 imports recall 99%: ripgrep 92.2%, excalidraw 89.9%, django 82.1%.
- SDD 18.3 calls recall 80% at Resolved or better: ripgrep 78.1%, django 39.4%.
- SDD 19 update after a save within 150 ms: 810.8 ms median at 100,000 synthetic files with links (67.5 ms at 10,000 passes).
- Index under 15% of source: the rule (decision 0041) is judged on `linux` and applies from 100 MB of source; it has no row here. The figures against 15% anyway: ripgrep 59.9%, tokio 90.3%, django 48.3% over; the 100 MB ceiling is met by all four.
- Topic search whole-query mean over 30 ms on both (tokio 30.6 ms, django 41.6 ms) and the first run about 217 to 228 ms; not the keystroke path.

## 10. Not measured, and why

- Accuracy on tokio (no safe way to run `rust-analyzer scip` with build scripts and proc macros off).
- Accuracy rows were not measured at the Exact/SCIP-imported confidence (`atlas index --scip`): the SCIP edges depend on the outside file and are not pinned by the goldens.
- Cold index at 10,000 / 100,000 / 1,000,000 files, memory at 100,000 and 1,000,000 files with the webview, branch switch on a real repository, blast radius on a real 100,000-file graph, `linux` index size.
- Anything on a Mac or Windows machine; anything with a display or GPU.
- Repeat runs: every time above is one run (the 200-save rows are 200 runs of one scenario).
- Excalidraw body-only save timing (the test picked no file it can edit).
- The golden check in CI: CI does not fetch the test repositories, so `--check-golden` for the four repositories runs by hand only; a CI smoke step for `links-determinism` on this repository (as `layout-determinism` has) is named in the STORY COMPLETE message because workflows are out of scope here.

## Commands

```
cargo run --release -p atlas-testrepos -- fetch excalidraw django tokio ripgrep
atlas index <repo> --links --history --blame --json --cache-dir <fresh folder>
atlas index <repo> --links --check-golden <name>
cargo run --release -p atlas-index --example index -- <repo> --links --store <file>
cargo run --release -p atlas-index --example history -- <repo> --blame --again
cargo run --release -p atlas-bench -- links-determinism --host-label cloud-linux --repo <repo> --threads-a 1 --threads-b 4 --out docs/reports/m2/links-determinism
cargo run --release -p atlas-bench -- accuracy --host-label cloud-linux --repo <repo> --scip <index.scip> --store <index.sqlite> --lang <rust|python|typescript> --misses 40 --out docs/reports/m2/accuracy
cargo run --release -p atlas-bench -- blast-radius --host-label cloud-linux [--store <index.sqlite>] --out <dir>
cargo test --release -p atlas-index --test links_update measure_link_updates -- --ignored --nocapture
cargo test --release -p atlas-index --test links_update measure_branch_switch_with_links -- --ignored --nocapture
ATLAS_LINK_REPOS=<name> cargo test --release -p atlas-index --test links_update measure_open_on_test_repositories -- --ignored --nocapture
ATLAS_EDIT_REPOS=ripgrep,django cargo test --release -p atlas-index --test links_update seeded_edits -- --ignored --nocapture
```
