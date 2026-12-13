# M2 "Links", back-end stories: drafts

Draft numbers map to issues: 01 = #296, 02 = #297, 03 = #298, 04 = #299, 05 = #300, 06 = #301, 07 = #302, 08 = #303, 09 = #304, 10 = #305, 11 = #306, 12 = #307, 13 = #308, 14 = #309, 15 = #310, 16 = #311, 17 = #312, 18 = #313, 19 = #314, 20 = #315, 21 = #316, 22 = #317.

22 story drafts for the six back-end epics approved by decision 0037 (references, resolver, SCIP, graph queries, git history import, search back end). Written from the SDD, the decision records and the code on `main` at 002f38b (2026-12-13). Nothing in them was compiled or run. Library versions and licences named in the stories were read from the crates.io API on 2026-12-13 where the story says so; everything else is "to be verified by the session".

No story edits `crates/atlas-app`, `ui/`, `crates/atlas-render`, `crates/atlas-scene` or `crates/atlas-layout`. See "What the orchestrator should know" for the one place where that rule shapes the design.

Open questions are in `open-questions.md` (Q1 to Q31); each story lists the ones it relies on.

## Stories

| # | Title | Size | Model | Blocked by | Crates and main files |
| --- | --- | --- | --- | --- | --- |
| 01 | feat(graph): store schema 3 and shared types for links | l | opus | none | `atlas-core` (`refs.rs` new, `metric.rs`); `atlas-graph` (`schema.rs`, `edges.rs` new, `memory/mod.rs` one line); `atlas-resolve` (new, empty); `testdata/golden/*` |
| 02 | feat(graph): in-memory edges: file-level projection and incremental patch | m | opus | 01 | `atlas-graph` (`read.rs`, `memory/load.rs`, `memory/apply.rs` or `memory/edges.rs` new, `tests/memory.rs`) |
| 03 | feat(parse): reference extraction framework, cache format, Rust references | l | opus | 01 | `atlas-parse` (`symbols.rs`, `extract.rs`, `cache.rs`, `refs.rs` new, `lang/mod.rs`, `lang/rust.rs`, `queries/rust/refs.scm` new); fixture golden |
| 04 | feat(parse): references for TypeScript, JavaScript and Python | l | sonnet | 03 | `atlas-parse` (`lang/javascript.rs`, `lang/typescript.rs`, `lang/python.rs`, three `refs.scm` new, fixtures) |
| 05 | feat(resolve): resolver core, fallbacks, deterministic edges | m | opus | 01 | `atlas-resolve` (`src/core/*` new) |
| 06 | feat(index): resolve stage, `atlas index --links`, edges in the dump | m | opus | 03, 05 | `atlas-index` (`links.rs` new, `dump.rs`, `golden.rs`, `examples/index.rs`); `atlas-cli` (`cli.rs`, `index.rs`, `output.rs`); `testdata/golden/fixture-repo-links.*` new |
| 07 | feat(resolve): Rust resolver | l | opus | 03, 05 | `atlas-resolve` (`src/lang/rust.rs` new, `tests/fixtures/rust_ws/` new) |
| 08 | feat(resolve): TypeScript and JavaScript resolver | l | opus | 04, 05 | `atlas-resolve` (`src/lang/typescript.rs` new, `tests/fixtures/ts_mono/` new) |
| 09 | feat(resolve): Python resolver | m | sonnet | 04, 05 | `atlas-resolve` (`src/lang/python.rs` new, `tests/fixtures/py_pkg/` new) |
| 10 | feat(resolve): method calls through receiver types; interface calls | l | opus | 07, 08, 09 | `atlas-core` (`refs.rs`); `atlas-parse` (`cache.rs`, `lang/*`, queries); `atlas-resolve` (`core/receiver.rs` new, the three `lang/` modules) |
| 11 | feat(index): incremental re-resolution after a save | l | opus | 02, 06 | `atlas-index` (`links_update.rs` new, `update.rs`, `session.rs`, `tests/update.rs`, `examples/follow.rs`); `atlas-resolve` (`Prepared::update`) |
| 12 | spike(resolve): SCIP indexes for the test repositories | m | sonnet | none | `docs/research/scip-indexes.md` new; `crates/atlas-resolve/tests/fixtures/scip/` new (small fixtures only) |
| 13 | test(bench): accuracy harness against SCIP | l | opus | 01, 03 | `atlas-resolve` (`src/scip/read.rs`, `map.rs`, `truth.rs` new, `Cargo.toml` adds `scip`); `atlas-bench` (`suites/accuracy.rs` new, `suites/mod.rs`, `main.rs`, `lib.rs`) |
| 14 | feat(resolve): SCIP import as Exact edges | m | sonnet | 06, 13 | `atlas-resolve` (`src/scip/import.rs` new); `atlas-index` (`links.rs`); `atlas-cli` (`cli.rs`, `index.rs`) |
| 15 | feat(graph): blast radius, path between, synthetic graph, benchmark | m | sonnet | none | `atlas-graph` (`query/mod.rs`, `blast.rs`, `path.rs`, `synth.rs` new); `atlas-bench` (`suites/blast_radius.rs` new, `suites/mod.rs`, `main.rs`, `lib.rs`); `.github/workflows/ci.yml` one step |
| 16 | feat(graph): reach, landmarks, fan-in and fan-out, hubs, cycles | l | opus | 15 | `atlas-graph` (`query/scc.rs`, `reach.rs`, `fan.rs`, `cycles.rs` new, `tests/queries.rs` new) |
| 17 | feat(index): unused code, measure stage, `atlas query` | l | sonnet | 02, 06, 16 | `atlas-graph` (`query/unused.rs` new, `read.rs`); `atlas-index` (`measure.rs` new, `links.rs`, `session.rs`); `atlas-cli` (`query.rs` new, `cli.rs`, `main.rs`) |
| 18 | feat(git): history walk, changes-with, blame | l | opus | none | `atlas-git` (`history.rs`, `cochange.rs`, `blame.rs` new, `Cargo.toml` gix features, three examples) |
| 19 | feat(index): store git history, metrics, changes-with edges | m | sonnet | 01, 18 | `atlas-graph` (`history.rs` new); `atlas-index` (`history.rs` new); `atlas-cli` (`cli.rs`, `index.rs`) |
| 20 | feat(index): full-text index: words, FTS5 fill, ranked query | l | opus | 01, 03 | `atlas-parse` (`text.rs` new, `symbols.rs`, `cache.rs`, `lang/mod.rs`); `atlas-graph` (`text.rs` new); `atlas-index` (`text.rs` new, one call each in `cold.rs` and `update.rs`, `examples/search_text.rs` new) |
| 21 | feat(graph): fuzzy name search ranked by reach | m | opus | none | `atlas-graph` (`search/*` new, `examples/search_names.rs` new, `tests/search.rs` new) |
| 22 | test(index): link goldens, determinism, back-end report | m | sonnet | 10, 11, 14, 17, 19, 20 | `testdata/golden/*`; `atlas-bench` (`suites/links_determinism.rs` new); `docs/reports/m2/*` new; `.github/workflows/ci.yml` one step |

Labels use the areas that exist on the repository: the M1 index stories (#79, #82) are labelled `area:cli`, so the `feat(index)` stories here are too; there is no `area:index` or `area:bench` label.

## Can start now, in parallel

- **01** store schema and shared types (everything else in the resolver, SCIP, history-store and text-index lines waits for it)
- **12** SCIP indexes spike (no code overlap with anything)
- **15** blast radius, path between and the benchmark (new files in `atlas-graph` and `atlas-bench`)
- **18** git history, changes-with and blame (inside `atlas-git` only)
- **21** fuzzy name search (new files in `atlas-graph`)

01, 15 and 21 each add one `pub mod` line to `crates/atlas-graph/src/lib.rs`; that is the only overlap among the five.

Then, as each lands:

- after 01: **02**, **03**, **05**; after 01 and 18: **19**; after 15: **16**
- after 03: **04**, **13**, **20**; after 03 and 05: **06**, **07**
- after 04 and 05: **08**, **09**; after 02 and 06: **11**; after 06 and 13: **14**; after 02, 06 and 16: **17**
- after 07, 08, 09: **10**
- last: **22**

## Longest dependency chain

01 → 03 → 04 → 08 → 10 → 22 (six stories; the TypeScript line). The Rust line is one shorter (01 → 03 → 07 → 10 → 22), as are 01 → 03 → 06 → 11 → 22 and 01 → 05 → 06 → 17 → 22.

The gate measurement does not sit at the end of the chain: the harness (13) can run after 01 and 03, and reports recall 0 until 06 and the resolvers land, then real numbers after each of 07, 08, 09 and 10.

## Files more than one story edits

Stories were cut along file lines, but these overlaps remain. Each pair is ordered by "Blocked by" or named in both stories.

| File or area | Stories | Note |
| --- | --- | --- |
| `atlas-graph/src/schema.rs`, the schema version | 01 only | 01 creates every M2 table (edges, sites, name index, author, blame, text index) in one bump to version 3, so 19 and 20 add only API files. A later story that must change DDL bumps again and re-blesses goldens. |
| `atlas-parse` `extract.rs`, `cache.rs`, `symbols.rs`, `lang/mod.rs`, and the constants `EXTRACT_FORMAT`, `FORMAT` | 03, then 04, 20 in parallel, then 10 | 04 should touch only language files and queries. 04, 10 and 20 each bump `EXTRACT_FORMAT`: after merging `main`, take the next free value and re-bless. |
| `testdata/golden/fixture-repo.*` (checked in CI) | 01, 03, 04, 10, 20 (every extraction or schema change), 06 and 17 for `fixture-repo-links` | Text conflicts in digests cannot be merged by hand: the merge-keeper must re-run `ATLAS_BLESS=1 cargo test -p atlas-index --test golden` after merging `main`. |
| `testdata/golden/{excalidraw,django,tokio,ripgrep}.*` (not checked in CI) | 01 re-blesses (schema line); stale from 03 until 22 re-blesses with links | Stated in 03 and 22. |
| `atlas-index/src/update.rs`, `session.rs` | 11 and 20 (and the session hook of 17) | Each keeps its logic in a new file with one call site. Whichever merges second resolves the conflict. |
| `atlas-index/src/links.rs` | 06 creates; 14 and 17 add to it | Ordered by "Blocked by". |
| `atlas-cli/src/cli.rs`, `index.rs` | 06, then 14, 17, 19 | One flag or subcommand each; small conflicts. |
| `atlas-bench` `main.rs` (one `Cli` struct), `lib.rs` (`Options`), `suites/mod.rs` | 13, 15, 22 | One suite each; small conflicts. |
| `atlas-graph/src/query/mod.rs` | 15 creates; 16, 17 add one line each | Ordered. |
| `atlas-resolve/src/lang/mod.rs` (`all()`) | 07, 08, 09 add one line each; 10 edits all three modules | 10 runs after them. |
| `.github/workflows/ci.yml` | 15, 22 (and 13 if fixtures exist) | One smoke step each. |
| `AGENTS.md` command table | none | Sessions list new rows in STORY COMPLETE; the orchestrator edits. |

## What the orchestrator should know

1. **22 stories, not 12 to 18.** At half a day to a day each, the scope did not fit in 18 without stories that are clearly too large (ten are already `size:l`). If fewer sessions are wanted, the least harmful merges are: 12 into 13 (spike plus harness), 09 into 04 (Python references plus Python resolver), and 14 into 22. The riskiest for size as drafted are 03, 10, 11 and 20; 10 names its own split (by language).
2. **`atlas-app` pins the shape of `atlas-index`'s public types (Q1).** `Stage`, `IndexEvent`, `IndexSummary` and `atlas_index::GraphChange` are matched exhaustively or built as full literals in `crates/atlas-app`. So every story adds new entry points and types beside the old ones (`index_links`, `LinkEvent`, `index_history`, callbacks on `SessionOptions`) and leaves links off in the app. Consequence: until an M2 interface story wires them, links, measures, history and search exist only through `atlas index --links`, `atlas query` and the examples. A one-line ruling on Q1 before 06 starts would save rework either way.
3. **Index size (Q3).** The store is already over the 15% budget on small repositories (QUESTIONS 38). Stories 01, 03, 06, 19 and 20 each add to it. Story 01 adds `Store::table_bytes` so every story reports its share, and 22 reports the total. Nothing is capped without a ruling.
4. **The accuracy definition (Q6, Q7, Q8) decides the gate numbers.** The harness is built so each rule is a small function that can be changed after the owner rules, and so SCIP index files are supplied by path from outside CI.
5. **The blast-radius budget has no real 100,000-file graph in M2 (Q16).** The benchmark uses a seeded synthetic graph; `linux` is C and has no resolver until M3.
6. **No session should be told its numbers are gate numbers.** Gate rows come from the M1 Mac (decision 0001): cold index with links, blast radius. Accuracy is machine-independent.
7. **Model names.** `model:opus` is on the stories with a hard algorithm (reach, receiver types, incremental equality, name search), a cross-cutting format (01, 03, 06) or gate-defining judgement (13). The rest are `model:sonnet`.

## What each story unblocks in the later M2 interface work

Epic names are from the "M2 Links" table in `docs/plan/backlog.md`.

| Story | Unblocks |
| --- | --- |
| 01, 02 | Everything that reads edges: Connections on the map (ribbons, bundling), Tools and panels (Connections tab reads `edges_from`, `edges_to`, `sites_of`) |
| 03, 04 | Nothing directly; inputs to 05 to 11, 13, 20 |
| 05 to 10 | Connections on the map: ribbons and arcs, confidence styling (Exact, Resolved, Likely, Possible), focus; Tools and panels: Connections tab; Inspector rows held back in M1 (imports, used by, callers, callees: issue #138) |
| 06, 11 | The wiring story that turns links on in the app (Q1); focus and "selection to lit connections" (needs in-memory edges current after a save) |
| 12, 13, 14 | Gate: M2 gate report (accuracy rows); confidence styling for Exact; a setting or command to point the app at a SCIP file |
| 15 | Tools and panels: blast radius tool, path tool, exportable lists; Gate: blast-radius benchmark |
| 16 | Scene: building height under the Structure lens (flat since M1, QUESTIONS 20); landmark labels at every zoom level (SDD 10); hub badges and "hubs leave default bundles" (SDD 6.3); Lenses: Dependencies, Cycles; cycles tool |
| 17 | Lenses: Unused; Tools and panels: unused tool; `atlas query` for the MCP slice C1 (decision 0029); lens "top list" for graph lenses |
| 18, 19 | Git lenses: Churn, Hotspots, Age, Owners, Knowledge risk, the time window, changes-with edges in the History lens; Inspector History tab |
| 20 | Search: `text:` search in the search box; MCP `search` tool (decision 0029) |
| 21 | Search: fuzzy name search in the search box, map preview of results; MCP `where_is` |
| 22 | Gate: M2 gate report; the planning of the interface stories (real edge counts per repository for the 150-ribbon cap and bundling) |

Not covered by any story here, and needed by the interface work: External nodes and docks from manifests (Q9), Tests edges (Q23), symbol-grain blast radius (Q17), per-window lens values, CODEOWNERS and team mapping, and the app wiring itself (Q1).
