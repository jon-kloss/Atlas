# Atlas backlog

Every milestone from SDD 23, broken into epics and story titles, each tied to SDD sections. M0 stories are written in full as GitHub issues. M1 to M6 stay at title level until their milestone is next; titles here are a starting point and will be corrected when detailed.

Gates are quoted from SDD 23.1. Decision records are in `docs/decisions/`.

## M0 Proof (2 weeks)

**Gate:** 1,000,000 synthetic buildings at 60 frames per second on both reference machines. A 100,000-file repo parsed inside the budget. The web layer draws over the scene and forwards input inside its budget on macOS, Windows and Linux.

| Epic | Story | Issue | SDD |
| --- | --- | --- | --- |
| Foundations | Cargo workspace scaffold, licence, CI on three systems | #2 | 18.1, 22 |
| Foundations | Benchmark harness and one report format | #3 | 19, decisions 0002, 0015 |
| Foundations | Test-repository fetcher with pinned commits | #4 | 23.2, decision 0007 |
| Renderer proof | Synthetic city generator: 1,000,000 buildings on the 4.3 grid | #5 | 4.3, decision 0008 |
| Renderer proof | Renderer core: wgpu window, camera-relative coordinates, map camera, instanced buildings | #6 | 18.5, 17.2 |
| Renderer proof | Ground tiles, level of detail, culling and per-frame caps | #7 | 18.5, 19, decision 0004 |
| Renderer proof | Frame-time capture along a scripted camera path | #8 | 19, decisions 0002, 0003 |
| Indexer proof | File walk with ignore rules and content hashing | #9 | 18.2 stage 1, 20, 21 |
| Indexer proof | Parallel tree-sitter parse and index benchmark | #10 | 18.2 stage 3, 19, decision 0005 |
| Overlay proof | Tauri shell: native wgpu surface under a transparent webview | #11 | 18.8, 22 |
| Overlay proof | Input forwarding from the web layer, with latency measured | #12 | 18.8, 19, decision 0006 |
| Overlay proof | Compositing self-test and docked-layout fallback probe | #13 | 18.8, 17.3, decision 0009 |
| Overlay proof | Frame-time capture inside the shell with the web layer on | #14 | decision 0003 |
| Overlay proof | Renderer in the webview: WebAssembly build and the same frame benchmark (comparison only) | #16 | 18.1, 15.2, decision 0016 |
| Gate | M0 gate report: every number against its budget | #15 | 23.1, 19, decision 0001 |

## Between M0 and M1

| Story | SDD |
| --- | --- |
| Competitor review: run Mindwalk, Floorplan, Codemaps and CodeCharta on the test repositories and write up the results (research; Jon runs anything needing an account) | 24, 25.3, decision 0012 |
| Linux layering research: how the native map and the web layer share a window on X11 and Wayland, with a prototype where a machine allows (working assumption, `QUESTIONS.md` item 8) | 18.8, 22, decision 0017 |

## M1 Map (6 weeks)

**Gate:** Two runs give a byte-identical layout. Replaying 500 commits moves fewer than 2% of plots in any stretch of 100 commits. Five developers each find three named things in an unfamiliar repo.

| Epic | Story titles | SDD |
| --- | --- | --- |
| Core types | Node ids and identity rules; node and edge kinds; metric keys; error types | 5.1, 18.1, 18.4 |
| Graph store | SQLite schema and cache location; in-memory arrays and CSR edges; schema-version rebuild | 18.4 |
| Walk | Kind-of-file classification; generated and vendored detection; unit discovery; symlink and awkward-path rules; file watcher with 50 ms batching | 4.1, 5.2, 18.2, 21 |
| Parse | Symbol extraction for TypeScript and JavaScript; for Python; for Rust; line counting and size buckets; parse cache by content hash; parse-problem reporting | 4.1, 5.3, 18.2 |
| Git basics | First-commit times for layout order; rename detection feeding identity | 4.3, 5.1 |
| Layout | Size buckets with 15% hysteresis; first survey; rules for change; lock file read and write; share layout to `.atlas/`; re-survey offer; districts, regions and `atlas.toml` grouping; determinism test; 500-commit stability replay | 4.3, 4.1, 23.3 |
| Scene | Building shapes by kind; height and colour from a lens (Structure and Size); floors from symbols; level-of-detail selection per zoom level; scene diffs to the renderer | 4.1, 4.2, 9, 18.5 |
| Renderer | Five zoom levels with hysteresis and cross-fade; picking through an id buffer; in-scene labels (MSDF); Night and Blueprint themes; bloom, tone mapping and anti-aliasing with step-down; idle stop; 2D mode; low-power mode | 4.2, 4.4, 17.3, 18.5 |
| API | Typed commands and events with generated TypeScript; binary channels for large payloads | 18.8 |
| Interface shell | Window layout regions in overlay and docked arrangements; Zustand mirror of Rust state; design tokens and fonts; identity bar, breadcrumb and zoom ladder; minimap and compass; status area; controls for mouse, trackpad and keyboard; first-launch, indexing and error states | 10, 17.1, 17.2, 17.3, 18.8 |
| Inspector | Overview tab per selection kind; Code tab with CodeMirror 6 (read, edit, save, tabs, on-disk change handling); highlighting from the tree-sitter parse | 13.1, 17.1 |
| Editors | Open in VS Code; editor rows as data | 13.2 |
| CLI | `atlas [path]`, `atlas index`, `atlas doctor` | 18.7 |
| Gate | Findability test kit for five developers, 3D and 2D; M1 gate report | 23.1, 23.3, 24 |

### M1 stories as issues (2026-12-11)

The title-level table above was the starting point; these are the stories as written. Epic "Index pipeline" was added (no backlog title covered the driver that joins walk, git, parse and store). The two "Between M0 and M1" research stories are issues too.

| Epic | Issues |
| --- | --- |
| Core types | #60, #61 |
| Graph store | #62, #63, #64 |
| Walk | #65, #66, #67, #68, #69, #70 |
| Parse | #71, #72, #73, #74, #80, #81 |
| Git basics | #75, #76, #77, #78 |
| Index pipeline | #79, #82, #85 |
| CLI | #83, #84 |
| Layout | #86, #87, #88, #89, #90, #91, #92, #93, #94, #95, #96 |
| Scene | #97, #98, #99, #100, #101, #102, #103, #111 |
| Renderer | #104, #105, #106, #107, #108, #109, #110, #112, #113, #114, #115, #116, #117, #118 |
| Between M0 and M1 | #119, #120 |
| API | #121, #122, #123 |
| Interface shell | #124, #125, #126, #127, #128, #129, #130, #131, #132, #133, #134, #135, #136, #137, #141 |
| Inspector | #138, #139, #140, #142, #143, #144 |
| Editors | #145, #146 |
| Gate | #147, #148 |

## M2 Links (6 weeks)

**Gate:** Accuracy targets in SDD 18.3 met on the test repos. Blast radius inside its budget.

| Epic | Story titles | SDD |
| --- | --- | --- |
| References | Reference extraction for TypeScript, Python and Rust; reverse index from name to referrers | 18.2, 18.3 |
| Resolver | Language resolvers for TypeScript, Python and Rust; unique-name and candidate fallbacks; method calls through receiver types; incremental re-resolution | 6.2, 18.3 |
| SCIP | SCIP import as Exact edges; accuracy harness against SCIP ground truth in CI | 18.3, 23.3 |
| Graph queries | Reach and landmarks; blast radius; path between; cycles; unused code; hubs | 4.1, 6.3, 6.5 |
| Connections on the map | Ribbons and arcs; bundling into highways along the containment tree; the 150-ribbon cap; focus; confidence styling; docks from manifests | 4.1, 6.2, 6.3, 18.5 |
| Tools and panels | Blast radius, path, cycles and unused tools; Connections tab; exportable lists | 6.5, 15.3 |
| Search | Fuzzy name search ranked by reach; full-text search (FTS5); prefixes and commands; map preview | 10 |
| Git lenses | History import (churn, age, authors, blame); Churn, Hotspots, Age, Owners and Knowledge risk lenses; time window; changes-with edges | 6.1, 9 |
| Lenses | Remaining graph and parser lenses; legend, range filter, top list, presets; custom lens file | 9 |
| Gate | Blast-radius benchmark; M2 gate report | 19, 23.1 |

## M3 Flows (6 weeks)

**Gate:** 90% of hand-counted entry points found. Risk markers at 95% precision on a labelled sample of 500.

| Epic | Story titles | SDD |
| --- | --- | --- |
| Languages | Parse and resolve for Go; C#; Java; C; C++ | 5.3, 18.3 |
| Adapters | Adapter format and loader; route matching across services; the 1.0 adapter set, one fixture project each; project adapters from `.atlas/adapters/` | 5.4, 23.3 |
| Archetypes and units | Archetype detection rules as data; deployable detection, walls and bridges; games detail (scenes, frame phases) | 5.2, 6.4 |
| Entry points | Entry-point catalogue and Flows panel; beacons | 7.2, 4.1 |
| Flows | Derived flow builder; playback transport, camera follow and step card; recorded flows from OpenTelemetry, Chrome traces and stack traces; authored flows; sequence view and exports | 7 |
| Failure | Error graph; risk-marker rules per language; edge cases per function; Failure view; outage drill; stack-trace paste; coverage import and Coverage lens | 8, 9 |
| Editors | Verify every launch template on each system; editor detection | 13.2 |
| Gate | Entry-point hand counts; labelled risk-marker sample; M3 findability test; M3 gate report | 23.1, 23.3 |

## M4 Learn (5 weeks)

**Gate:** On 100 fixed questions per test repo, 85% of answers are fully cited and judged correct. No uncited claim reaches the screen.

| Epic | Story titles | SDD |
| --- | --- | --- |
| Providers | Provider trait; Anthropic, Gemini and OpenAI-compatible implementations; keychain storage; model per feature | 12.5 |
| Grounding | Model tools over the graph; citation checker; "what was sent" log; secret screening and deny list; token caps and meter | 12.2, 12.3, 12.6, 12.7 |
| Features | Ask bar and conversation; Explain this at three depths; What breaks; Why; Tour me; Write it down | 11.4, 12.1 |
| Summaries | Summary cache by content hash; summarise-everything with cost estimate | 12.4 |
| Learning | Briefing; generated and authored tours with playback; reading order; glossary; notes private and shared; explored fog; history of this | 11 |
| Gate | Fixed question sets and scoring harness; prompt-injection and wrong-citation fixtures; M4 gate report | 23.1, 23.3 |

## M5 Change (5 weeks)

**Gate:** 20 real pull requests reviewed in Atlas. One agent session followed live from start to finish.

| Epic | Story titles | SDD |
| --- | --- | --- |
| Timeline | Scrubber from git statistics; playback; index this commit | 14.1 |
| Compare | Compare two points with change styling; partial re-parse; branch-switch morph; working-tree glow | 14.2, 14.4, 14.5 |
| Pull requests | `atlas pr` and `atlas diff`; review mode; AI review summary | 14.3, 12.1 |
| MCP | `atlas mcp` server with the eight read-only tools | 16.1 |
| Agents | Agent events and session token; `atlas agent install` for Claude Code; markers, trails, follow and conflicts; session replay | 16.2 |
| Editor extension | WebSocket bridge; VS Code extension with you-are-here, reveal and show flow | 10, 13.3 |
| Gate | 20-pull-request review log; live agent session; M5 gate report | 23.1 |

## M6 Ship (4 weeks)

**Gate:** Every budget in SDD 19 green in CI. Signed installers on three systems. A newcomer completes the briefing and one tour with no help.

| Epic | Story titles | SDD |
| --- | --- | --- |
| Accessibility | Outline view through platform accessibility APIs; full keyboard pass; high-contrast theme; reduced motion; text scale | 17.4 |
| Snapshots | `.atlasmap` writer and reader with format versions; `atlas snapshot`; fuzzing the reader | 15.2, 23.3 |
| Web viewer | WebAssembly build of graph, scene and renderer; viewer bundle with WebGL2 fallback | 15.2, 18.8, 22 |
| Exports and links | View, flow and list exports; `atlas://` links with lens and camera | 15.3, 15.4 |
| Settings and polish | Settings file and screens; coach marks; diagnostics; string catalogue | 17.5, 17.6 |
| Performance | A benchmark per budget in CI with 10% regression gate; debug overlay | 19 |
| Packaging | Signed installers for three systems; Homebrew, winget, `cargo install`; signed updates | 22 |
| Coverage of awkward cases | A test for every row of SDD 21 | 21, 23.4 |
| Docs and gate | User documentation; newcomer test; trademark check for the name; M6 gate report | 1, 23.1, 23.4 |
