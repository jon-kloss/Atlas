# M2 "Links", interface half: story drafts

35 story drafts (00 to 34) for everything in M2 that is drawn on the map or shown in the web layer. Decision 0043 lets this half start before the M1 gate. Four of the 35 are issues that already exist: 00 = #348 (running), 29 = #367, 30 = #368, and the Overview rows that #138 (closed) held back are story 22. The other 31 have no issue yet.

Written from `docs/SDD.md`, decisions 0029 and 0036 to 0043, `docs/plan/m2-backend.md`, `docs/plan/m2-open-questions.md` (Q numbers below are from that file), `docs/reports/m2/back-end.md`, `docs/research/usability-ideas.md` sections 4, 5 and 7, and the code on `main` at dfa9981 (2026-12-14). Nothing in this plan was compiled or run. File names marked "new" do not exist yet. Where a fact was looked for and not found, the text says "not found".

What `main` has today, read from the code:

- The app opens a repository with `SessionOptions::new(root)` in `crates/atlas-app/src/repo/live.rs`, so `links` is off. `crates/atlas-app/src/repo/progress.rs` maps only the walk, write, history and parse stages.
- `atlas-api` has two lenses (`LensId::Structure`, `LensId::Size`) and no command for edges, search, tools or history.
- `atlas-render` lights one hovered and one selected building (`set_highlight(hover, selected)`). It has no ribbon pass. `atlas-scene` has no ribbon data.
- `ui/src` has no search box (`ui/src/regions/Regions.tsx` says search belongs to M2). The inspector has the Overview and Code tabs. The tool rail has one tool, Lenses.
- No cyclomatic complexity is computed anywhere (`crates/atlas-parse/src/lib.rs` says so). No `External` node is ever created. No Tests edge is written. No CODEOWNERS reader: not found.
- `IndexSession` keeps edges current after a save when `links` is on, but it does not run the measure stage (`crates/atlas-index/src/links_update.rs`: "The session does not measure"). It walks first-commit times only; the full history walk and blame are the separate `index_history`.
- No personal settings file reader in `atlas-app`: not found. No file-save dialog dependency in `crates/atlas-app/Cargo.toml`: not found.

## Stories

| # | Title | Size | Model | Blocked by | Crates and main files |
| --- | --- | --- | --- | --- | --- |
| 00 | feat(render): highlight set: light a set of buildings in their lens colour and dim the rest (#348, running) | m | opus | none | As its issue says: `atlas-scene` (`lens.rs`, `worker.rs`, `labels.rs`), `atlas-render`, `atlas-app` session, `atlas-api`, `atlas-shots`. Exact files: ask its session |
| 01 | feat(app): links and measures on in the open repository | l | opus | none | `atlas-app` (`repo/live.rs`, `repo/pipeline.rs`, `repo/driver.rs`, `repo/progress.rs`, `repo/mod.rs`, `repo/tests.rs`, `examples/open.rs`, `examples/live_update.rs`); `atlas-api` (`state.rs`, `lib.rs`); `ui` (`api/bindings.ts`, `state/reduce.ts`, `state/fixture.json`, `regions/status/*`, `api/mock/index.ts`) |
| 02 | feat(index): git history and blame in the open session | m | sonnet | 01 | `atlas-index` (`session.rs`, `history.rs`); `atlas-app` (`repo/live.rs`, `repo/progress.rs`, `repo/driver.rs` one hook); `atlas-api` (`state.rs`); `ui` (`regions/status/*`) |
| 03 | feat(api): connection and tool queries, with a mock | m | opus | none (merges after 01) | `atlas-api` (`links.rs` new, `frame.rs`, `lib.rs`); `atlas-app` (`repo/queries.rs` new, `api/links.rs` new, `api/mod.rs`, `api/binary.rs`); `ui` (`api/binary.ts`, `api/bindings.ts`, `api/mock/links.ts` new, `api/mock/index.ts`) |
| 04 | feat(app): search commands: names per keystroke, text and topics after a pause | m | opus | none (merges after 01) | `atlas-api` (`search.rs` new, `lib.rs`); `atlas-app` (`repo/search.rs` new, `api/search.rs` new, `api/mod.rs`, `api/binary.rs`, `repo/driver.rs` one hook); `ui` (`api/mock/search.ts` new, `api/bindings.ts`) |
| 05 | feat(ui): search box: names, paths, commands, preview and fly | l | opus | 04 | `ui` (`search/*` new, `regions/Regions.tsx`, `regions/Layout.tsx`, `regions/layout.css`, `regions/docked/Docked.tsx`, `input/keyRule.ts`, `state/store.ts`, `strings.ts`, `e2e/search.spec.ts` new) |
| 06 | feat(ui): `text:` and topic results, kept on the map | m | sonnet | 00, 05 | `ui` (`search/TextHits.tsx` new, `search/TopicHits.tsx` new, `search/kept.ts` new, `regions/legend/Legend.tsx` one line, `regions/minimap/draw.ts`); `atlas-app` (`repo/search.rs`) |
| 07 | feat(scene): ribbon set: highways along the containment tree and the 150 cap | l | opus | none | `atlas-scene` (`ribbons.rs` new, `ribbons/route.rs` new, `ribbons/cap.rs` new, `lib.rs` one line, `tests/ribbons.rs` new, `examples/scene_stats.rs`) |
| 08 | feat(render): ribbon pass: strips, kind colour, confidence line style, pulses | l | opus | 00, 07 | `atlas-render` (`renderer/passes/ribbons.rs` new, `shaders/ribbon.wgsl` new, `renderer/passes/mod.rs`, `renderer/mod.rs`, `renderer/frame.rs`, `map.rs`, `theme.rs`, `synthetic.rs`, `viewer.rs`); `atlas-shots` (`scenes.rs`, references); `atlas-bench` (`suites/frame/features.rs`, `mod.rs`, `gate.rs`) |
| 09 | feat(app): highways on the map from the open repository, current after a save | m | opus | 01, 07, 08 | `atlas-app` (`repo/ribbons.rs` new, `repo/driver.rs`, `repo/live.rs`, `repo/mod.rs`, `shell.rs` or `shell/repo_glue.rs`); `atlas-scene` (`worker.rs`) |
| 10 | feat(app): focus: a selection lights its connections and dims the rest | m | opus | 00, 09 | `atlas-app` (`session/mod.rs`, `session/state.rs`, `session/focus_links.rs` new, `repo/ribbons.rs`, `shell.rs`); `atlas-scene` (`ribbons.rs`); `atlas-api` (`state.rs`, `lib.rs`); `ui` (`regions/legend/Legend.tsx` one line) |
| 11 | feat(scene): hub badges, hub edges out of the default bundles, landmark labels at every level | m | sonnet | 09, 13 | `atlas-scene` (`labels.rs`, `ribbons/cap.rs`, `input.rs`, `from_graph.rs`); `atlas-app` (`repo/place.rs`, `repo/ribbons.rs`); `atlas-shots` (`scenes.rs`, references) |
| 12 | feat(render): pick a connection; Connection overview and hover card | l | opus | 03, 10 | `atlas-render` (`renderer/passes/pick.rs`, `shaders/pick.wgsl`, `map/pick.rs`); `atlas-scene` (`pick.rs`); `atlas-app` (`session/pick.rs`, `repo/overview/mod.rs`, `shell.rs`); `atlas-api` (`lib.rs`, `overview.rs`); `ui` (`inspector/overview/ConnectionOverview.tsx` new, `regions/HoverCard.tsx`) |
| 13 | feat(scene): Structure height from reach; Dependencies, Cycles and Unused lenses; one table of lenses | m | opus | 00, 01 | `atlas-scene` (`lens.rs` split into `lens/mod.rs` and `lens/defs.rs` new, `from_graph.rs`); `atlas-api` (`state.rs`, `lens.rs`); `atlas-app` (`repo/lenses.rs`, `repo/mod.rs`); `ui` (`regions/lensInfo.ts`, `regions/rail/LensesPanel.tsx`, `regions/legend/Legend.tsx`, `strings.ts`, `api/mock/fixture.ts`) |
| 14 | feat(parse): cyclomatic complexity per function and per file | m | sonnet | none | `atlas-core` (`metric.rs`); `atlas-parse` (`complexity.rs` new, `extract.rs`, `cache.rs`, `lang/*`); `testdata/golden/*` |
| 15 | feat(scene): Git lenses: Churn, Age, Owners, Knowledge risk, and the time window | l | opus | 02, 13 | `atlas-scene` (`lens/defs.rs`, `lens/git.rs` new); `atlas-app` (`repo/lenses.rs`, `repo/windows.rs` new); `atlas-api` (`lens.rs`, `state.rs`, `lib.rs`); `ui` (`regions/lensInfo.ts`, `strings.ts`) |
| 16 | feat(scene): Complexity, Hotspots, Language and Public API lenses | m | sonnet | 13, 14 (Hotspots also 15) | `atlas-scene` (`lens/defs.rs`, `lens/parser.rs` new); `atlas-app` (`repo/lenses.rs`); `atlas-api` (`state.rs`); `ui` (`regions/lensInfo.ts`, `strings.ts`) |
| 17 | feat(ui): legend with real units, top list of 20, time-window control | m | sonnet | 13 | `ui` (`regions/legend/Legend.tsx`, `regions/legend/Scale.tsx` new, `inspector/overview/TopList.tsx` new, `inspector/overview/RepoOverview.tsx`); `atlas-api` (`lens.rs`); `atlas-app` (`api/lenses.rs`) |
| 18 | feat(scene): range filter: a two-handled slider hides what is outside a range | m | opus | 13, 17 | `atlas-scene` (`select.rs`, `worker.rs`, `lens/mod.rs`); `atlas-app` (`session/state.rs`, `repo/mod.rs`); `atlas-api` (`lens.rs`, `lib.rs`); `ui` (`regions/legend/RangeFilter.tsx` new); `atlas-shots` |
| 19 | feat(app): lens presets saved in `.atlas/` | m | sonnet | 17, 18 | `atlas-core` (`config.rs` or `preset.rs` new); `atlas-app` (`repo/presets.rs` new, `api/mod.rs`); `atlas-api` (`preset.rs` new); `ui` (`regions/rail/LensesPanel.tsx`, `regions/rail/Presets.tsx` new) |
| 20 | feat(app): custom lens from a CSV or JSON file | m | sonnet | 13 | `atlas-scene` (`lens/custom.rs` new, `lens/defs.rs`); `atlas-app` (`repo/custom_lens.rs` new, `api/mod.rs`); `atlas-api` (`lens.rs`); `ui` (`regions/rail/LensesPanel.tsx`) |
| 21 | feat(app): changes-with arcs for the selected file under the Git lenses | s | sonnet | 10, 15 | `atlas-app` (`session/focus_links.rs`, `repo/ribbons.rs`); `atlas-scene` (`ribbons.rs`); `atlas-render` (`theme.rs` pink) |
| 22 | feat(ui): Overview rows: imports, used by, callers, callees, connections in and out | m | sonnet | 03 | `atlas-api` (`overview.rs`); `atlas-app` (`repo/overview/mod.rs`, `repo/overview/containers.rs`, `repo/overview/tests.rs`); `ui` (`inspector/FileOverview.tsx`, `inspector/SymbolOverview.tsx`, `inspector/overview/ModuleOverview.tsx`, `inspector/overview/EdgeRows.tsx` new, `api/mock/overview.ts`) |
| 23 | feat(ui): Connections tab | m | sonnet | 03 | `ui` (`inspector/Tabs.tsx`, `inspector/Inspector.tsx`, `inspector/connections/*` new, `inspector/inspector.css`, `e2e/connections.spec.ts` new) |
| 24 | feat(ui): History tab | m | sonnet | 02, 23 | `atlas-api` (`history.rs` new); `atlas-app` (`repo/history.rs` new, `api/mod.rs`); `ui` (`inspector/Tabs.tsx`, `inspector/history/*` new, `api/mock/history.ts` new, `e2e/history.spec.ts` new) |
| 25 | feat(ui): tools panel and blast radius, lit by depth | l | opus | 00, 03 | `ui` (`tools/*` new, `regions/rail/ToolRail.tsx`, `state/store.ts`, `icons.tsx`, `strings.ts`, `e2e/tools.spec.ts` new); `atlas-app` (`repo/queries.rs`, `session/state.rs`) |
| 26 | feat(ui): path between two nodes | m | sonnet | 10, 25 | `ui` (`tools/PathTool.tsx` new, `regions/rail/ToolRail.tsx` one row); `atlas-app` (`session/focus_links.rs`) |
| 27 | feat(ui): cycles and unused tools | m | sonnet | 10, 25 | `ui` (`tools/CyclesTool.tsx` new, `tools/UnusedTool.tsx` new, `regions/rail/ToolRail.tsx` two rows); `atlas-app` (`session/focus_links.rs`) |
| 28 | feat(app): export a list as CSV or JSON | s | sonnet | 25 | `atlas-app` (`api/export.rs` new, `Cargo.toml` if a dialog crate is added); `atlas-api` (`export.rs` new); `ui` (`components/ExportButton.tsx` new) |
| 29 | feat(ui): first open: the short briefing, the first-view rule and the "Show me around" tour (#367) | l | opus | 00, 01; better after 09 and 11 | As its issue says, plus: `atlas-api` (`briefing.rs` new); `atlas-app` (`repo/briefing.rs` new); `ui` (`inspector/overview/Briefing.tsx` new, `tour/*` new) |
| 30 | feat(ui): feature introductions at first contact, and a review of merged features (#368) | m | sonnet | 29 | As its issue says: `ui` (`intro/*` new, `strings.ts`); `atlas-app` (a per-user store in the cache folder) |
| 31 | feat(app): use a SCIP index file for Exact edges | s | sonnet | 01 | `atlas-app` (`args.rs`, `repo/pipeline.rs`, `repo/scip.rs` new, `api/mod.rs`); `atlas-index` (`session.rs` one field); `atlas-api` (`state.rs`, `lib.rs`); `ui` (`search/commands.ts`, `regions/status/*`) |
| 32 | feat(index): CODEOWNERS and team mapping for the Owners lens | m | sonnet | none (lens part after 15) | `atlas-walk` or `atlas-index` (`owners.rs` new); `atlas-core` (`config.rs`); `atlas-graph` (`history.rs`) |
| 33 | feat(index): Tests edges and the Tests lens | m | sonnet | 16 | `atlas-index` (`measure.rs`, `tests_edges.rs` new); `atlas-core` (`metric.rs`); `atlas-scene` (`lens/defs.rs`); `ui` (`regions/lensInfo.ts`) |
| 34 | test(bench): M2 gate report and the Mac run sheet for the interface rows | m | sonnet | all others | `atlas-bench` (`gate/m2.rs` new, `gate/mod.rs`, `main.rs`); `docs/reports/m2/` (`GATE.md` new, `hosts.toml` new, `interface-run.md` new, `checks/*.md` new) |

Sizes: 8 `l`, 24 `m`, 3 `s`. No story is larger than `l`. Stories 05, 08, 12, 15 and 25 are the ones most likely to grow; each names its own split below.

## Rules that hold for every story

- **One pull request each.** A session that finds its story will not fit in one reviewable pull request sends a SIGN-OFF REQUEST with the split.
- **Tests.** Unit tests beside the code. DOM tests for every new component. One Playwright spec where a user sees something (`ui/e2e/`, against the mock backend). Reference screenshots (`atlas-shots`, regenerated on Linux with lavapipe) where the look of the map changes.
- **GPU tests skip silently without an adapter.** The `atlas-render` tests print "skipped" and pass when there is no adapter (see the header of `crates/atlas-render/tests/bloom.rs`). Install Mesa lavapipe and set `ATLAS_REQUIRE_ADAPTER=1` before trusting a local pass of `atlas-render` or `atlas-shots` tests. A software adapter never gives a frame time or a gate number.
- **Not verified in the container.** Anything with a window, a frame rate, a trackpad or a real GPU is checked on Jon's M1 Mac and reported as *not verified here*. Windows is not covered (decision 0024).
- **Three levels (decision 0039).** Every story states in its issue how the user finds the feature, how it teaches its controls at first contact, and what question about the repository it answers. Until story 30 lands, a story puts its introduction text in `ui/src/strings.ts` and shows nothing; story 30 wires all of them to the shared mechanism. Guardrails: skippable, shown once, one at a time.
- **Repository text is text.** Names, paths, code lines and author names are inserted as text, never as HTML (SDD 20).
- **API rules.** A command that can return more than 200 rows or 8 KB answers with a binary frame (`crates/atlas-api/src/lib.rs`). Bindings are regenerated with `cargo run -p atlas-app --example export-bindings`.

## Personal data: authors

Author names and e-mail addresses from an analysed repository are personal data. Stories 02, 15, 24, 29 (the "who to ask" row), 32 and 34 touch them. For all of them:

- Names and e-mails stay in the local index cache (SDD 20: user-only permissions). They reach the screen of the person who opened the repository and nothing else.
- They are never written to fixtures, golden files, dumps, reference screenshots, e2e screenshots, benchmark reports, logs, pull requests or issue comments. `atlas-index`'s briefing already never reads author names; keep it so.
- Fixtures, mocks and screenshots use invented authors ("Author A", "Author B") and invented addresses under `example.invalid`.
- A measurement on a real repository reports counts only (authors, rows, bytes), never a name.
- E-mail addresses are not shown in the interface at all in M2. Default assumption; see the questions for Jon.
- Each of these stories has a test that fails if a fixture or golden under `testdata/`, `ui/src/api/mock/` or `ui/e2e/` contains an `@` followed by a domain other than `example.invalid`.

## Budgets every map story holds

From SDD 19 and decision 0004. Stories 00, 07 to 12, 18 and 21 change what is drawn.

| Budget | Value | Where it is enforced today | What the story must do |
| --- | --- | --- | --- |
| Building instances per frame | 4,000, merged blocks included | `atlas-scene/src/select.rs`; the frame benchmark fails a frame over it (`atlas-bench/src/suites/frame/mod.rs`) | Add no building instance. Ribbons, badges and marks are not buildings and must not be drawn as building instances |
| Draw calls per frame | 200, text, post and one pick included | `FrameStats::draw_calls` in `atlas-render/src/renderer/frame.rs` | The ribbon pass adds a fixed, small number of draws (target: 2, solid and dashed, plus 1 in the pick pass). Story 08 reserves them the way `PICK_MAX_DRAWS` is reserved, so selection keeps the room |
| Labels per frame | 60 | `MAX_LABELS` in `atlas-scene/src/labels.rs` | Hub badges, landmark labels, result labels and counts on district labels compete inside the 60. No story raises it |
| Ribbons per frame | 150 | Nowhere yet | Story 07 enforces it in `ribbons/cap.rs` (weakest merge upward). Story 08 adds `FrameStats::ribbons` and makes the frame benchmark fail a frame over 150, beside the existing three checks |
| Frame time | p99 16.6 ms at 2560 by 1440 physical pixels | Frame benchmark, judged on the M1 Mac | Story 08 adds a `ribbons` name to `--features` (on in `all`), so the gate run draws 150 ribbons on the 1,000,000-building city and `--ablate` reports the cost of the pass alone |
| Selection to lit connections | 16 ms | Nowhere yet | Story 10 prints the time from the selection event to the ribbon and highlight data being handed to the renderer, at 100,000 synthetic files |
| Search | First results in 30 ms | Back-end timing tests only | Story 04 measures inside the app process at 1,000,000 files. Only names and paths are on the keystroke path |
| Blast radius | 100 ms, depth 3, 100,000 files | `atlas-bench blast-radius` | Story 25 adds nothing to the query; it reports panel time separately |
| Panels | Open or update within 100 ms | Nowhere | Each panel story smoke-tests in CI with no threshold and lists the Mac check |
| Idle | No drawing when nothing moves | Renderer | Pulses on ribbons are animation. Default: pulses run only while a focus or a tool is active, and stop under reduced motion (static arrows, SDD 17.4). Highways at rest have no pulse, so idle still means no drawing |

How the cap check covers the new geometry: the frame benchmark already fails a run when a frame is over 4,000 instances, 200 draw calls or 60 labels. Story 08 adds the fourth check (150 ribbons) and a synthetic ribbon workload (`atlas-render/src/synthetic.rs`) so the check runs with no repository. Story 09 adds a check with real data: `scene_stats` prints the ribbon count per zoom level for a store built by `atlas index --links`.

Real edge counts to design against (`docs/reports/m2/back-end.md`, cloud container): file-to-file edges are 845 on ripgrep, 10,441 on tokio, 6,296 on excalidraw and 33,613 on django; the synthetic 100,000-file graph has 546,068. Hubs: 0, 5, 12 and 0. So the 150 cap binds on every test repository at every level, and bundling is not optional.

## The stories

Each entry: goal, plan, tests, what only the Mac can show, and SDD gaps with the default to use.

### Wiring

**00 feat(render): highlight set (#348, running).** Not rewritten here. What later stories need from it: a command that hands a set of node ids with a strength each to the scene, counts per district for labels, marks for the minimap, a legend line. Stories 06, 10, 25, 27 and 29 call it. If its API differs from this, those stories follow the issue.

**01 feat(app): links and measures on in the open repository.**
- Goal: the app's graph holds edges and the measure metrics (reach, fan-in, fan-out, cycle size, hub, unused), and keeps them current after a save. This is Q1.
- Plan: set `SessionOptions::links` and `on_links` in `repo/live.rs`; run `index_links` with `measure` after the cold index in `repo/pipeline.rs`; map `LinkEvent` to `IndexStage::Resolve` and `IndexStage::Measure` in `repo/progress.rs` ("buildings, then connections", SDD 17.3); add a links state to the API snapshot and a `linksChanged` event carrying a generation and at most 100 nodes, shaped like `ChangedFiles`; update the full struct literals in `repo/live.rs` and `repo/tests.rs`.
- Tests: `repo/tests.rs` with a fake pipeline that emits link events; `tests/open_repo.rs` on the fixture repository expects edges in the graph; `examples/open.rs` prints link time; a save through `examples/live_update.rs` with links on.
- Mac only: save-to-map with links on a real repository against 150 ms; warm start against 1 second with edges loaded.
- Gap: the session does not re-measure after a save, so reach and unused go stale. Default: re-measure in the background once link updates have been quiet for 2 seconds, and mark measure-based lens values "updating" until then. The measure stage took 0.09 s on django in the container.
- Three levels: none; no control. Says so.

**02 feat(index): git history and blame in the open session.**
- Goal: commit counts, last-change time, author counts, changes-with edges and blame lines are in the store while a repository is open.
- Plan: a `history` option on `SessionOptions` that runs `index_history` on the existing history thread after links, then blame in the background (Q19 default); `HistoryEvent` mapped to `IndexStage::History` with "N commits" and "blame N of M"; cancel on shutdown and on a new `HEAD`; "needs git history" and "history goes back to DATE" states (SDD 17.3) from `HistorySummary::complete` and `oldest_time`.
- Tests: session tests on a small generated git repository with invented authors; shutdown during blame; no git.
- Mac only: nothing visual. Blame took 61 s on django in the container; report the Mac time.
- Gap: SDD has no budget for blame. Default: blame never blocks anything and the Owners and Knowledge risk lenses say "still reading history" until it ends.
- Privacy: see the section above.

**03 feat(api): connection and tool queries, with a mock.**
- Goal: one typed place for everything the inspector and tools read: edges in and out of a node grouped by kind and confidence, the code sites of one edge, blast radius, paths between, cycles, unused, hubs.
- Plan: types in `atlas-api/src/links.rs`; builders in `atlas-app/src/repo/queries.rs` over the in-memory graph (`blast_radius`, `paths_between`, `file_cycles`, `module_cycles`, `hubs`) and over the store for symbol grain (`edges_from`, `edges_to`, `sites_of`, `unused_symbols`); long answers as a new frame kind; mock answers in `ui/src/api/mock/links.ts` so interface stories start before the back end is wired.
- Tests: Rust tests on a fixture graph with edges of every kind and confidence; frame round trip in `ui/src/api/frame.test.ts`; `e2e/api.spec.ts` gains one call.
- Mac only: nothing.
- Gap: Q17, a symbol has no in-memory edges. Default: for a symbol, the first hop reads symbol edges from the store, later hops are at file grain, and the answer says which grain it used.

### Search

**04 feat(app): search commands.**
- Goal: `search_names` answers on every keystroke; `search_text` and `search_topic` answer after a pause.
- Plan: build `NameIndex` when the index is ready and patch it on every change (`NameIndex::apply`); set file ranks from reach after each measure; run name search split over the worker pool (`search_range`, `TopHits::merge`); text and topic through `atlas_index::text::search` and `atlas_index::topic::search` on a worker with the store; a newer request cancels an older one; hits carry match positions, the reason and strength for topics, and up to three lines for text.
- Tests: Rust tests on the fixture repository; a timing test at 1,000,000 synthetic files printed, not asserted; stale-answer test.
- Mac only: first results within 30 ms while typing in the real app.
- Gap: topic search averaged 30.6 ms and 41.6 ms in the container and over 200 ms on the first run. It is not the keystroke path (back-end report). Default: 150 ms pause before text and topic queries start.

**05 feat(ui): search box.**
- Goal: Ctrl+K or Cmd+K opens one box at top centre (SDD 17.1). Typing part of a name lists files and symbols; moving through the list previews on the map; Enter flies there. A command name runs a command (switch lens, 2D, theme, fit all, open a tool).
- Plan: `ui/src/search/` with the box, grouped list, keyboard handling and a command table; preview lights the row's node with the hover highlight and moves the camera only when the target is off screen; empty box shows landmarks and recent searches (kept per user in the cache, not the repository); `route:`, `table:`, `env:` and `@` say "arrives with a later milestone" instead of returning nothing.
- Tests: DOM tests for grouping, keys, stale answers and HTML in names; `e2e/search.spec.ts` with an e2e screenshot; docked layout check.
- Mac only: preview flights feel right; no dropped frames while typing.
- Gaps: the SDD does not say how many rows show. Default: 8 per group with "show all". Split if needed: commands move to their own story.
- Three levels: found by the visible box and its shortcut hint; first contact shows one line of example queries; level 3: the empty box lists the landmarks.

**06 feat(ui): `text:` and topic results, kept on the map.**
- Goal: `text:` and a phrase lists full-text hits with their lines. A plain word such as "database" lists topic matches grouped Strong, Likely, Mentioned, each with its reason (decision 0038). Shift+Enter keeps the result set lit through the highlight set: matches keep their lens colour, the rest dims.
- Plan: streamed groups under the name results; kind chips; the legend line "Lit: N files in M districts" with a clear button; minimap dots drawn in `minimap/draw.ts`; Esc clears.
- Tests: DOM tests; one e2e spec; one `atlas-shots` scene only if #348 did not already cover a lit set.
- Mac only: dim and lit read well in both themes on a real repository.
- Gap: decision 0038 leaves the default search scope open. Default: whole repository.

### Connections on the map

**07 feat(scene): ribbon set.**
- Goal: turn file-to-file edges plus the layout into at most 150 ribbons for a view. At Systems and Modules level all edges between two containers merge into one highway whose width is the count on a log scale (SDD 6.3).
- Plan: an edge-count table per container pair, built once and patched from `EdgeDelta`; routing along the containment tree (up from the source to the common container, down to the target) so a ribbon never crosses a building; the cap: rank by count, and past 150 merge the weakest into their parents' ribbon; ribbon instances carry two end points, control points, width, kind, confidence class and direction; determinism test (same input, same bytes).
- Tests: unit tests for the merge, the cap at exactly 150, routing on a three-level fixture, hubs left out when told; a timing test at 100,000 and 1,000,000 synthetic files (`atlas_graph::synth`); `scene_stats` prints ribbons per level.
- Mac only: nothing; pure data.
- Gaps: "shared exits" (SDD 6.3) have no data in `atlas-layout`: not found. Default: a container's exit is the midpoint of the plate edge that faces its parent's centre, computed in the scene, with no change to the layout or the lock file. A highway that mixes kinds: default colour is the kind with the largest count, and it is solid if more than half its count is Likely or better. Possible edges are left out of highways unless the toggle is on (SDD 6.2).

**08 feat(render): ribbon pass.**
- Goal: draw ribbon instances as strips along curves evaluated in the vertex shader (SDD 18.5). Width is count, colour is kind (SDD 6.1 colour families), Exact and Resolved solid, Likely solid and thinner, Possible dashed (SDD 6.2). Direction pulses come from a time value.
- Plan: new pass and shader; colours in `theme.rs` for Night and Blueprint; arcs rise above buildings in 3D and are flat lines in 2D; reduced motion draws static arrows; `FrameStats::ribbons`; the `ribbons` feature and the 150 check in the frame benchmark; six viewer rungs keep working.
- Tests: shader unit tests where the crate has them; new `atlas-shots` scenes (highways at whole-city view in both themes, a focused building, 2D, dashed and solid side by side, reduced motion); frame benchmark smoke in CI.
- Mac only: frame p99 with 150 ribbons on the 1,000,000-building city, the ablation row for the pass, how arcs read against bloom.
- Gaps: the SDD gives colour families, not values. Default: pick from the colour-blind-safe palette already in `theme.rs` and list the values in the pull request. Never colour alone: kind is also in the hover card. Split if needed: the benchmark changes become their own small story.

**09 feat(app): highways on the map.**
- Goal: when links are ready the city shows its highways; after a save they are current.
- Plan: the scene worker builds the ribbon set after the buildings stage; the camera level picks the bundle depth; `on_links` and `linksChanged` patch the table; ribbons arrive as their own stage so "connections" lands after "buildings" (SDD 17.3).
- Tests: driver tests with a fake scene; `scene_stats --store` on the fixture repository; live test: a save that adds an import adds a ribbon.
- Mac only: highways on ripgrep, tokio and django look right at each level; no hitch when they arrive.
- Gap: whether highways show at Files level and closer. Default: at Systems and Modules, highways; at Files and closer, nothing until a focus (story 10). This follows SDD 6: "bundled when you are far away and exact when you focus".
- Edits `shell.rs` or `shell/repo_glue.rs`: in the shell lane.

**10 feat(app): focus.**
- Goal: selecting a building, module, district or floor lights its inbound and outbound connections and dims the rest (SDD 6.5), within one frame (SDD 19).
- Plan: on selection, read the node's edges from the in-memory graph, build exact ribbons (still capped at 150, grouped by the far end's container when over), hand the neighbours to the highlight set; a "Possible" toggle, off by default; the legend line says what is lit; Esc clears.
- Tests: session tests for the neighbour set and the cap; a timing print at 100,000 synthetic files; one e2e spec for the legend line and toggle against the mock.
- Mac only: selection to lit under 16 ms on django; it reads well.
- Gap: a symbol selection. Default: symbol edges come from the store on a worker, so a floor's ribbons may arrive one frame or more after the file's; the story reports the time and the budget row is judged on file selections.
- Three levels: found by clicking anything; first contact line "lit: what this uses and what uses it"; level 3 is the feature itself.

**11 feat(scene): hub badges and landmark labels.**
- Goal: a hub (more than 5% of non-test files depend on it, floor 20) carries a badge and its edges are left out of the default bundles; one click shows them (SDD 6.3). The ten landmarks keep their labels at every zoom level (SDD 10).
- Plan: `MetricKey::Hub` and stored landmarks into `BuildingFlags` and label priorities; the badge is a text label like the parse-problem badge; "show hub edges" is a focus on the hub.
- Tests: label placement tests (landmarks survive at Systems level inside 60); ribbon tests with a hub; new reference screenshots.
- Mac only: badge and landmark labels are readable at every level.
- Gap: the SDD does not say what the badge looks like. Default: a short text mark in the label layer, not a new mesh.

**12 feat(render): pick a connection.**
- Goal: hovering a ribbon says what it is in words ("`a.rs` calls `b.rs` 14 times, Resolved"); clicking selects the connection and the inspector shows kind, confidence, count and every code location that creates it (SDD 17.1).
- Plan: ribbons in the id buffer; the selection type in the API grows from a node to a node or a connection (source, target, kind); the Connection overview reads `sites_of`; each site row opens the Code tab at the line.
- Tests: pick tests with lavapipe; session and DOM tests; one e2e spec.
- Mac only: thin ribbons are easy enough to hit.
- Gaps: a highway stands for many edges. Default: its overview lists the 20 largest file pairs and the totals per kind. Split if needed: hover card first, selection second.

### Lenses

**13 feat(scene): Structure height from reach, and the graph lenses.**
- Goal: under Structure, height is reach (SDD 4.1), which has been flat since M1 (QUESTIONS 20). Add Dependencies (colour fan-out, height fan-in), Cycles (member or not, size of the cycle) and Unused (confidence that code is dead, lines that could be removed).
- Plan: first move the lens definitions into one table (`lens/defs.rs`) so a later lens is one row and one value function; then read `MetricKey::Reach`, `FanIn`, `FanOut`, `CycleSize`, `Unused`; two-hue and member scales in the API legend; "possibly unused" as a second, lighter class.
- Tests: lens unit tests; the lens-set timing test still passes; reference screenshots change for Structure where the scene source has reach, with the reason in the pull request; DOM test for the lens panel; `e2e/lenses.spec.ts`.
- Mac only: the skyline under Structure on a real repository; the 400 ms tween between lenses.
- Gap: QUESTIONS 45 (constants and statics are left out of unused). Default: as built in #390, and the Unused legend carries the note "provisional until entry points exist (M3)".

**14 feat(parse): cyclomatic complexity.**
- Goal: complexity per function and per file for Rust, TypeScript, JavaScript and Python, stored as metrics. Needed by Complexity and Hotspots (SDD 9).
- Plan: count decision points in the existing tree walk; two new metric keys; bump `EXTRACT_FORMAT`; re-bless goldens.
- Tests: fixtures per language with hand-counted values; the golden suite.
- Mac only: nothing. Report the change in parse time and index size.
- Gap: the SDD does not define which nodes count. Default: 1 plus each `if`, loop, `match` or `switch` arm beyond the first, `catch`, conditional expression and short-circuit operator; listed in the pull request.

**15 feat(scene): Git lenses and the time window.**
- Goal: Churn (commits and lines changed in the window), Age (time since last change, time since creation), Owners (who has the most lines, number of authors), Knowledge risk (share of lines by one person, lines at risk). The legend switches the window between 30, 90 and 365 days and all time (SDD 9).
- Plan: values per window from `Store::churn_since(cutoff)` computed on a worker when the lens or window changes; Age from the commit-time metrics; Owners and Knowledge risk from `AuthorCount`, `TopAuthorLines`, `BlameLines` and `blame_of`; "needs git history" and shallow-clone notes (SDD 17.3).
- Tests: lens tests on a generated repository with invented authors; window switch test; DOM and e2e with invented authors.
- Mac only: lens switch time on django; legend readable.
- Gaps: blame has no time dimension, so Knowledge risk cannot follow the window. Default: the window applies to Churn and Hotspots; Knowledge risk uses all blamed lines and its legend says so. Owners colours: at most 8 authors get a colour, the rest are "others". Split if needed: Owners and Knowledge risk become their own story.
- Privacy: see the section above. Reference screenshots and e2e screenshots for these lenses use the synthetic scene and invented names only.

**16 feat(scene): Complexity, Hotspots, Language and Public API lenses.**
- Goal: the remaining parser lenses of SDD 9. Hotspots is churn percentile times complexity percentile.
- Plan: one row each in the lens table; Language from the graph's language column; Public API from the exported flag the unused query already reads; below file level, floors take their own symbol's colour for complexity, unused and public API (SDD 9).
- Tests: lens tests; DOM test; e2e.
- Mac only: floors coloured per symbol at Symbols level.
- Gap: floor colours need per-symbol values in the floor strip table. Default: if that table has no room, this story sends a SIGN-OFF REQUEST and ships file-level colours first.

**17 feat(ui): legend, top list, time-window control.**
- Goal: the legend always shows the lens name, the colour scale with real units and what height means; the inspector's Overview with nothing selected, or with a district or module selected, shows the 20 highest-ranked items for the lens, each row flying to its building (SDD 9).
- Plan: scale components per scale kind; `list_ranked_files` already exists as a binary command, reuse it; the window control sits in the legend and only shows for lenses that use it.
- Tests: DOM tests per scale kind; e2e with a screenshot of the legend.
- Mac only: nothing beyond a look.
- Gap: with nothing selected the Overview is the briefing (SDD 17.1), which story 29 builds. Default: the top list is a section under the briefing's three lines.

**18 feat(scene): range filter.**
- Goal: a two-handled slider hides every building outside a range of the lens value (SDD 9).
- Plan: the range is part of the scene's selection step, so hidden buildings are not instances and do not count against 4,000; their plots stay; merged blocks drop out when every file in them is outside.
- Tests: select tests; chunk equivalence still passes; a reference screenshot; DOM test for the slider with keyboard use.
- Mac only: dragging the slider is smooth on the 1,000,000-building city.
- Gap: whether ribbons to hidden buildings stay. Default: they are hidden too.

**19 feat(app): lens presets.** Goal: save a lens, a range and a camera position under a name; personal by default, written to `.atlas/presets/` only when the user picks "share" (SDD 9, 15.1, 20). Plan: a small TOML format with a version; list, save, apply, delete commands; a section in the lenses panel. Tests: round trip; a refused write outside `.atlas/`; DOM and e2e. Mac only: nothing. Gap: the SDD names no file format. Default: one TOML file per preset; a preset may carry a search query (research 4.7).

**20 feat(app): custom lens file.** Goal: load a CSV (`path,value` or `path,value,height`) or the same fields as a JSON array, and show it as the Custom lens (SDD 9). Plan: a parser with a size limit and clear errors with line numbers; unknown paths counted, not fatal; chosen through a command in the search box. Tests: parser tests with bad input; lens test. Mac only: nothing. Gaps: no file dialog in the app today. Default: the path is typed or pasted into the command, or dropped on the window; categorical values are not supported in M2 (numbers only).

**21 feat(app): changes-with arcs.** Goal: with a Git lens active, a selected file shows pink arcs to the files it is usually committed with (SDD 6.1). Plan: read `ChangesWith` edges for the selection; draw through the focus path of story 10; counted inside the 150. Tests: session test; one reference screenshot. Mac only: a look. Gap: SDD 6.1 says "History lens only", and SDD 9 has no lens of that name. Default: shown under Churn, Hotspots and Age, and listed in the History tab; see the questions for Jon.

### Inspector

**22 feat(ui): Overview rows.** Goal: a file's Overview gains "imports" and "used by"; a symbol's gains "callers" and "callees"; a module's gains "connections in and out" (SDD 17.1; held back by #138). Plan: at most 20 rows each with a "show all" that opens the Connections tab; each row selects and flies; confidence as a word and a line style, never colour alone; refresh on `linksChanged`. Tests: Rust builders on the fixture graph; DOM tests; `e2e/inspector.spec.ts`. Mac only: click through on ripgrep and compare with the code. Gap: "tests that reach it" needs story 33 and is left out until then.

**23 feat(ui): Connections tab.** Goal: a plain list of everything in and out of the selection, grouped by kind, each row a jump to code (SDD 6.5). Plan: a third tab; groups by direction then kind; a windowed list; the row opens the Code tab at the first site; a Possible toggle; counts per group. Tests: DOM tests with 5,000 rows; e2e spec. Mac only: panel update within 100 ms on a django hub file. Gap: order inside a group. Default: by count, then path.

**24 feat(ui): History tab.** Goal: for a file: commits, last change, first commit, authors by lines, and "usually changed together" with a share (research 7.4). Plan: `get_history(node)` from `history_of`, `blame_of` and `ChangesWith` edges; for a module or district, totals. Tests: Rust tests on a generated repository with invented authors; DOM and e2e with invented authors. Mac only: nothing beyond a look. Gap: the SDD lists the tab and not its content. Default: as above; no commit messages in M2. Privacy: names only, no e-mails; see the section above.

### Tools and panels

**25 feat(ui): tools panel and blast radius.**
- Goal: a Tools entry in the rail; Blast radius shows everything that depends on the selection to a chosen depth (default 2), with counts per district and per depth, lit by depth on the map (SDD 6.5, research 7.2).
- Plan: the panel frame and one tool; depth control 1 to 5; highlight-set strengths by layer; rows fly to their file; the Possible toggle; the answer states its grain (Q17).
- Tests: DOM tests; `e2e/tools.spec.ts`; Rust test for symbol-grain first hop.
- Mac only: panel time on django; the depth shading reads.
- Gaps: SDD 17.1's rail lists Lenses, Flows, Failure, History, Tours and Agents, and no home for these tools. Default: one rail entry named "Tools"; see the questions for Jon. Split if needed: the panel frame first, blast radius second.
- Three levels: found in the rail and as a command in search; first contact line; level 3: "N files in M districts depend on this".

**26 feat(ui): path between.** Goal: pick two nodes and see the shortest dependency paths (SDD 6.5). Plan: two pick slots filled from the selection or search; up to 20 paths (Q15 default); the chosen path drawn as ribbons through the focus path; "no path" says which direction was tried. Tests: DOM and e2e. Mac only: a look. Gap: none beyond Q15.

**27 feat(ui): cycles and unused tools.** Goal: every cycle between files and between modules, ranked by size, the chosen one drawn as a closed loop; unused files and symbols with a separate "possibly unused" group (SDD 6.5). Plan: two lists from story 03's commands; the loop drawn through the focus path; unused carries the provisional note and the count of things left out (QUESTIONS 45). Tests: DOM and e2e. Mac only: the loop reads as a loop. Gap: Q11 (one cycle per strongly connected component) stands; "possibly unused" stays as SDD 6.5 defines it (only Possible edges point at it), per QUESTIONS 45 (b).

**28 feat(app): export a list.** Goal: blast radius, unused, cycles and lens top lists export as CSV or JSON (SDD 15.3). Plan: one command that takes a list id and a format and writes to a path the user chose, never inside the repository unless the user picks it; paths relative to the repository root in the file. Tests: Rust tests for both formats and quoting; DOM test. Mac only: the save dialog. Gap: no dialog crate in the app: not found. Default: add the Tauri dialog plugin after checking its licence and current version; if it cannot be added, export copies to the clipboard.

### Teaching and first open

**29 feat(ui): first open (#367).** Not rewritten. Placement: it needs the highlight set (00) and landmarks from measures (01). Its first-view rule names highways and landmark labels, so it is better started after 09 and 11; docks and beacons do not exist in M2 and the rule shows none. The briefing data comes from `atlas_index::briefing` (`briefing(store)`), which exists; the API command and the panel are this story's. The "who to ask" row is left out (it would show author names and needs CODEOWNERS).

**30 feat(ui): feature introductions (#368).** Not rewritten. Placement: after 29. It also wires the introduction text every story in this plan left in `strings.ts`. Its review table should say that name search was not a merged M1 feature (no search box was found on `main`); it arrives with story 05.

### SCIP

**31 feat(app): use a SCIP index file.** Goal: point the app at a SCIP file so covered files get Exact edges (SDD 18.3, Q28). Plan: `--scip <file>` on `atlas-app` and a command "Use a SCIP index" in the search box; the path is remembered per repository in the cache folder, not in the repository; the status area says how many documents were used and how many were stale; a mismatched index is refused with the reason. Tests: on the small SCIP fixtures in `crates/atlas-resolve/tests/fixtures/scip/`. Mac only: nothing. Gaps: `SessionOptions` has no SCIP field: not found; this story adds one. After a save, that file's Exact edges become resolver edges (Q28 default), and the status line says so. No settings screen exists until M6.

### Back-end pieces this half needs

**32 feat(index): CODEOWNERS and team mapping.** Goal: the Owners lens colours by the CODEOWNERS entry when there is one, and people map to teams in `atlas.toml` (SDD 9). Plan: read `CODEOWNERS` from its usual places; last matching pattern wins; store an owner label per file; `[teams]` in `atlas.toml`. Tests: pattern fixtures. Mac only: nothing. Gap: not in any back-end story. Default: built in M2; if Jon moves it, story 15 ships Owners by blame only.

**33 feat(index): Tests edges and the Tests lens.** Goal: test, tested or untested; number of tests that reach a file (SDD 9, Q23). Plan: derive Tests edges in the measure stage from imports and calls out of test files; a metric for "tests that reach it"; one lens row; the symbol Overview row. Tests: measure tests on the fixture. Mac only: nothing. Gap: Q23 default (derived, not written by the resolver).

### Gate

**34 test(bench): M2 gate report and Mac run sheet.**
- Goal: `atlas-bench gate --milestone m2` writes `docs/reports/m2/GATE.md` from the reports in that folder, and one run sheet lists every Mac step for this half.
- Rows: accuracy per language against SDD 18.3 (from the accuracy reports; QUESTIONS 47 decides which targets stand); blast radius p99 against 100 ms; frame p99 with ribbons on, and the ablation; the four per-frame caps; selection to lit; search first results; save-to-map with links; cold index with links at 10,000 files; warm start; memory with the webview; index size by decision 0041.
- Run sheet (`interface-run.md`), in order: fetch the test repositories; `atlas-bench frame --host-label m1-mac --out docs/reports/m2`, the same with `--ablate --mode offscreen`; `atlas-bench blast-radius --host-label m1-mac`; open ripgrep, tokio and django in the app and work through one check file per story under `checks/` (highways, focus, pick a ribbon, each lens, range filter, search, each tool, each tab, first open and tour, SCIP); the teaching tasks (`atlas-bench teaching check`).
- Tests: gate parser tests like `gate/m1.rs`; `--require-complete` fails while a row is missing.
- Not verified here: every row on the sheet. The story reports container numbers only as container numbers.

## Dependency graph

```
00 (#348, running) ─┬─ 06 (with 05)
                    ├─ 08 (with 07) ── 09 (with 01) ─┬─ 10 ─┬─ 12 (with 03)
                    │                                │      ├─ 21 (with 15)
                    │                                │      ├─ 26 (with 25)
                    │                                │      └─ 27 (with 25)
                    │                                └─ 11 (with 13)
                    ├─ 13 (with 01) ─┬─ 15 (with 02) ── 21
                    │                ├─ 16 (with 14) ── 33
                    │                ├─ 17 ── 18 ── 19
                    │                └─ 20
                    ├─ 25 (with 03) ─┬─ 26, 27
                    │                └─ 28
                    └─ 29 (with 01; better after 09, 11) ── 30

01 ─┬─ 02 ─┬─ 15
    │      └─ 24 (with 23)
    ├─ 09, 13, 29, 31
    └─ (03 and 04 merge after it)

03 ─┬─ 22
    ├─ 23 ── 24
    ├─ 25
    └─ 12

04 ── 05 ── 06
07 ── 08
14 ── 16
32 (free; its lens part after 15)
34 last
```

Longest chain: 07 → 08 → 09 → 10 → 12 → 34 (six stories). The lens line is the same length: 01 → 13 → 17 → 18 → 19 → 34.

## Waves

A wave is a set of stories that can run at once given the file overlaps below. A story moves up as soon as its own blockers merge; it does not wait for the whole wave.

**Running:** 00.

**Wave 1, can start now:**
- **01** links and measures on in the app (everything that reads edges in the app waits for it)
- **03** connection and tool queries with a mock (new files; one-line registrations)
- **04** search commands (new files; its one hook in `repo/driver.rs` is added after 01 merges)
- **07** ribbon set (inside `atlas-scene`, new files only)
- **14** cyclomatic complexity (inside `atlas-parse` and `atlas-core`)
- **32** CODEOWNERS (no overlap with anything here)

**Wave 2:** 02 (after 01); 05 (after 04); 08 (after 00 and 07); 13 (after 00 and 01); 22 and 23 (after 03).

**Wave 3:** 06 (after 00, 05); 09 (after 01, 07, 08); 15 (after 02, 13); 16 (after 13, 14); 17 (after 13); 20 (after 13); 24 (after 02, 23); 25 (after 00, 03); 31 (after 01).

**Wave 4:** 10 (after 09); 11 (after 09, 13); 18 (after 17); 28 (after 25); 33 (after 16).

**Wave 5:** 12 (after 03, 10); 19 (after 18); 21 (after 10, 15); 26 and 27 (after 10, 25); 29 (after 09 and 11, see the shell lane; it can start in wave 3 on 00 and 01 alone if the first-open work should not wait for highways).

**Wave 6:** 30 (after 29).

**Last:** 34.

**Lanes (one story at a time in each):**

| Lane | Order | Why |
| --- | --- | --- |
| `crates/atlas-app/src/shell.rs` and `shell/repo_glue.rs` | 00 (if it edits them), 09, 10, 29 (if it edits them), 12 | Decision 0043: stories that edit `shell.rs` run one at a time. 01 is planned to stay inside `repo/`; if it must touch `shell.rs` it takes the lane first. Any other story that finds it needs `shell.rs` sends a SIGN-OFF REQUEST and queues |
| `atlas-scene` lens module | 00, then 13 (which splits it into a table), then 15, 16, 20, 33 in parallel as one row each | 13 rewrites the module |
| `atlas-render` `renderer/mod.rs`, `map.rs`, pick pass | 00, 08, 12 | Same module |
| `atlas-app` `repo/driver.rs`, `repo/live.rs` | 01, then 02 and 04 (one hook each), then 09 | 01 rewrites the open path |
| `atlas-scene` `ribbons*` and `atlas-app` `session/focus_links.rs` | 07, 09, 10, then 11, 21, 26, 27 as small additions | Same module |
| `ui/src/inspector/Tabs.tsx`, `Inspector.tsx` | 23, 24 | Each adds a tab |
| `ui/src/regions/legend/Legend.tsx` | 13, 17, 18; 06 and 10 add one line each | 17 rewrites the legend |
| `ui/src/tools/`, `regions/rail/ToolRail.tsx` | 25, then 26 and 27 | 25 creates the panel |
| `ui/src/search/` | 05, 06; 20 and 31 add one command each | 05 creates it |

Merge priority: fixes from Jon's Mac testing come before any story here (decision 0043).

## Files more than one story edits

| File or area | Stories | Note |
| --- | --- | --- |
| `crates/atlas-api/src/lib.rs` (`ApiEvent`, `Backend`), `state.rs` (`Snapshot`, `LensId`) | 01, 02, 03, 04, 10, 12, 13, 15, 16, 18, 31 | One variant, method or field each. `Snapshot` is built as a full literal in tests and in `ui/src/state/fixture.json`: whoever merges second regenerates the fixture with `ATLAS_WRITE_FIXTURE=1 cargo test -p atlas-app --lib session` |
| `ui/src/api/bindings.ts` (generated) | every story that adds a command or event | Never merged by hand. After merging `main`, run `cargo run -p atlas-app --example export-bindings`; `crates/atlas-app/tests/bindings.rs` fails while it is stale |
| `crates/atlas-app/src/api/mod.rs` (`collect_commands!`, `API_COMMANDS`), `api/binary.rs` (`BINARY_COMMANDS`) | 03, 04, 15, 19, 20, 24, 28, 29, 31 | One line each; each story keeps its wrappers in its own new file |
| `ui/src/api/mock/index.ts` | 01, 03, 04, 24, 29 | One import and one route each; mock data in new files |
| `ui/src/strings.ts`, `ui/src/state/store.ts`, `ui/src/icons.tsx` | most interface stories | Each adds its own block at the end of its section |
| `crates/atlas-shots` references | 00, 06, 08, 11, 13, 18, 21 | New scenes are new files. A story that changes an existing image says so. After merging `main`, regenerate with the command in `AGENTS.md`; images are never merged by hand |
| `atlas-bench` `suites/frame/*` | 08 only | 34 reads the reports, it does not change the suite |
| `testdata/golden/*` | 14, 33 | Re-bless after merging `main`, as in the back-end plan |
| `crates/atlas-core/src/metric.rs` | 14, 33 | New keys; take the next free values after merging `main` |
| `crates/atlas-index/src/session.rs` | 02, 31 | One option each |
| `AGENTS.md` command table | none | Sessions list new rows in STORY COMPLETE; the orchestrator edits |

## Not covered by any story here

- **Docks and External nodes** (SDD 4.1, 6.4; backlog "docks from manifests"). The back end creates no `External` node and stores no edge that leaves the repository (Q9); it only counts them. Docks would need a back-end story, a layout rule for plots outside the wall (which touches the lock file and the determinism gate) and a new shape. See the questions for Jon. Until then the first-view rule and the Dock overview show no docks.
- **Bridges and walls** (SDD 6.4): M3, with adapters.
- **`route:`, `table:`, `env:` search** (SDD 10): M3. **`@person` search**: needs owners (stories 15 and 32); not planned in this half. **A question with AI on**: M4. **Pattern search**: not decided (decision 0038).
- **Coverage, Risk, Entry points and Platforms lenses**: M3 or later.
- **Per-symbol lens values below file level** beyond what story 16 attempts.
- **Outline view and table of results** (SDD 17.4): M6.
- **The MCP slice and `atlas context`** (decision 0029, C1): no interface; planned separately.
- **Settings screens** (SDD 17.5): M6. Stories 19, 20 and 31 use commands instead.
- **Windows and Linux desktops**: not verified (decisions 0017, 0024).

## Risks

1. **The 150 cap makes most of the graph invisible.** Every test repository has far more file edges than 150. If highways look arbitrary, story 07's merge rule is the place to change, and it is pure data with tests. Cut order if time runs out: pulses, then pick a connection (12), then changes-with arcs (21).
2. **Frame time with ribbons is unknown.** Nothing with ribbons has run on a GPU. Story 08 is the first time it can be measured, and only on the Mac. If p99 misses, ribbons step down with the quality governor before buildings do. Default; it needs a decision record.
3. **Stale measures after a save.** Reach, hubs, cycles and unused are recomputed only by the measure stage. Story 01's background re-measure is new behaviour and not in the SDD.
4. **Accuracy shapes what the map says.** Calls recall is under target on two repositories (QUESTIONS 47), and 18% to 23% of references were unresolved on the four test repositories. Focus and blast radius will miss real connections. Every list and legend that depends on edges says "found by static analysis" with the confidence shown.
5. **Save-to-map with links at 100,000 files** was 811 ms median before the patching work. After it, a body-only save was 10.3 ms and a structural save 99.0 ms median for `apply_batch`, both in the container on synthetic files (back-end report, sections 6.1 and 6.2). Not measured on the Mac or with the scene and ribbons updating.
6. **`shell.rs` is a 2,079-line single lane.** Five stories may need it. If the lane backs up, a small refactor story that moves the per-frame submission out of `shell.rs` pays for itself; not planned until the first two lane stories report.
7. **Lens module contention.** Seven stories touch lens code. Story 13's table split is what makes the rest parallel; if it slips, the lens line becomes serial.
8. **Personal data in screenshots.** The Owners lens and History tab are the first features that put names on screen. The fixture check in the privacy section is the guard; reviewers should also look at every new image.
9. **Teaching text spread over 30 stories.** Until 30 lands nothing shows it, so wording drifts. Story 30 reviews all of it in one pass.
10. **Scope.** 35 stories is more than the back-end half's 22. Least harmful cuts, in order: 20 custom lens, 19 presets, 33 Tests lens, 32 CODEOWNERS, 21 changes-with arcs, 12 pick a connection. None of them is needed for the M2 gate as SDD 23.1 words it.

## Open points with a default (no answer needed to start)

| # | Point | Default | Stories |
| --- | --- | --- | --- |
| A | Re-measure after a save | Background, after 2 quiet seconds; values marked "updating" | 01, 13 |
| B | Where highways show | Systems and Modules only; closer levels show ribbons on focus | 09, 10 |
| C | Exits for routing | Midpoint of the plate edge facing the parent's centre; no layout change | 07 |
| D | Mixed highways | Colour of the largest kind; solid when over half is Likely or better | 07, 08 |
| E | Pulses and idle | Pulses only during a focus or tool; none at rest; static arrows under reduced motion | 08, 10 |
| F | Symbol-grain focus and blast radius | First hop from the store, later hops at file grain, grain stated | 03, 10, 25 |
| G | Knowledge risk and the time window | Window applies to Churn and Hotspots only | 15 |
| H | Complexity definition | Decision points listed in story 14 | 14, 16 |
| I | Range filter and ribbons | Ribbons to hidden buildings hide too | 18 |
| J | Text and topic delay | 150 ms pause; names and paths on every keystroke | 04, 05 |
| K | SCIP path | Flag and command; remembered in the cache folder, never in the repository | 31 |
| L | Export target | User-chosen path through a dialog; clipboard if no dialog crate passes the licence rule | 28 |
| M | "Possibly unused" | As SDD 6.5; QUESTIONS 45 (b) not adopted | 13, 27 |
| N | History tab content | Counts, dates, authors by lines, changed-together list; no commit messages | 24 |

Each default that adds to or narrows the SDD (A, B, E, G, M) needs a decision record before the gate, as `AGENTS.md` rule 1 says.

## Open questions for Jon

Only product choices the SDD does not settle. Each has a default, so no story waits.

1. **Docks in M2 or M3?** The backlog puts "docks from manifests" in M2, but the back end has no External nodes and docks need a layout rule outside the wall. Default: move docks to M3 with the adapters, where outside services also arrive. M2 shows no docks.
2. **Where do blast radius, path, cycles and unused live?** SDD 17.1's rail has no entry for them. Default: one rail entry, "Tools", and each tool is also a command in the search box.
3. **Which lens shows changes-with?** SDD 6.1 says "History lens only"; SDD 9 has no History lens. Default: arcs under Churn, Hotspots and Age for the selected file, and a list in the History tab.
4. **Author names on screen.** The Owners lens, Knowledge risk and the History tab show names from git. Default: names shown, e-mail addresses never shown, and a setting to show "Author 1, Author 2" instead is left for M6 settings.
5. **CODEOWNERS and teams in M2?** SDD 9 wants them for Owners; no story built them. Default: yes, story 32; Owners by blame alone if it slips.
6. **Do ribbons give way before buildings when the frame rate drops?** Default: yes, ribbons lose pulses first, then thin out, before bloom and anti-aliasing step down.
7. **Is this half part of the M2 gate?** SDD 23.1 words the gate as accuracy and blast radius only. Default: the gate stays as written; the interface rows in `GATE.md` are reported beside it, and a miss on the frame time or on a per-frame cap is treated as blocking, as it was at M0 and M1.

Still open from before and needed by this half: QUESTIONS 45 (unused, before story 27 ships), 47 (which accuracy targets stand, before story 34), 48 (pinch in the docked layout; no story here depends on it).
