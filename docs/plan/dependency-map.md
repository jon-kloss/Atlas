# Dependency map

The single record of what blocks what. Mirrored in each issue under "Dependencies". A story is `status:ready` only when everything that blocks it is merged.

## M0 Proof

| Story | Title | Blocked by | Blocks | Model | Size |
| --- | --- | --- | --- | --- | --- |
| #2 | Workspace scaffold, licence, CI | none | #3, #4, #5, #6, #9 | sonnet | M |
| #3 | Benchmark harness and report format | #2 | #8, #10, #12, #14, #15 | sonnet | M |
| #4 | Test-repository fetcher | #2 | #10 | sonnet | S |
| #5 | Synthetic city generator | #2 | #7 | sonnet | M |
| #6 | Renderer core | #2 | #7, #11 | opus | M |
| #7 | Tiles, level of detail, culling, caps | #5, #6 | #8 | opus | L |
| #8 | Frame-time capture (gate) | #3, #7 | #14, #15, #16 | opus | M |
| #9 | File walk and hashing | #2 | #10 | sonnet | S |
| #10 | Parallel parse and index benchmark (gate) | #3, #4, #9 | #15 | sonnet | M |
| #11 | Tauri shell with transparent webview | #6 | #12, #13, #14, #16 | opus | L |
| #12 | Input forwarding and latency (gate) | #3, #11 | #15 | opus | M |
| #13 | Compositing self-test and docked layout | #11 | #15 | opus | M |
| #14 | Frame capture inside the shell (gate) | #8, #11 | #15 | sonnet | S |
| #15 | M0 gate report (gate) | #8, #10, #12, #13, #14, #16 | none | sonnet | S |
| #20 | Bug: atlas-bench echoes an unbounded host label | none | none | haiku | S |
| #16 | Renderer in the webview: WebAssembly comparison (gate, informational) | #8, #11 | #15 | opus | L |

```mermaid
flowchart LR
  S2["#2 Scaffold + CI"] --> S3["#3 Bench harness"]
  S2 --> S4["#4 Repo fetcher"]
  S2 --> S5["#5 Synthetic city"]
  S2 --> S6["#6 Renderer core"]
  S2 --> S9["#9 File walk"]
  S5 --> S7["#7 Tiles + LOD + caps"]
  S6 --> S7
  S6 --> S11["#11 Tauri shell"]
  S3 --> S8["#8 Frame capture"]
  S7 --> S8
  S3 --> S10["#10 Parse + index bench"]
  S4 --> S10
  S9 --> S10
  S3 --> S12["#12 Input forwarding"]
  S11 --> S12
  S11 --> S13["#13 Self-test + docked"]
  S8 --> S14["#14 Shell frame capture"]
  S11 --> S14
  S8 --> S15["#15 Gate report"]
  S10 --> S15
  S12 --> S15
  S13 --> S15
  S14 --> S15
  S8 --> S16["#16 In-webview comparison"]
  S11 --> S16
  S16 --> S15
```

Planned waves, at most three sessions at once and never two stories in one area together unless both are `parallel-safe`:

1. #2
2. #3, #5, #6 (then #4 and #9 as slots free up)
3. #11 first, as soon as #6 merges (decision 0016: get the overlay answer early), then #7, #10
4. #8, #12, then #13 (same area as #12, so after it)
5. #14, #16
6. #15, then the gate report and stop for Jon

Longest chain: #2, #6, #7, #8, #14, #15.

## M1 Map

Issues #60 to #148, written 2026-12-11 after the M0 go (decision 0027). Each issue's "Dependencies" section mirrors this table. A story is `status:ready` only when everything that blocks it is merged.

| Story | Epic | Model | Size | Blocked by | Blocks |
| --- | --- | --- | --- | --- | --- |
| #60 node ids, kinds, flags, repo paths, metric keys and error … | Core types | opus | m | nothing | #61, #62, #65, #71, #76, #86, #121 |
| #61 identity rules so ids survive renames and reappearing cont… | Core types | opus | m | #60 | #78, #79 |
| #62 SQLite store with the 18.4 schema, cache location and type… | Graph store | sonnet | l | #60 | #63, #64, #79, #95, #125 |
| #63 rebuild on schema-version mismatch, single writer lock and… | Graph store | sonnet | m | #62 | #82, #83, #137 |
| #64 in-memory graph as parallel arrays with CSR edges in both … | Graph store | sonnet | m | #62 | #82, #103, #125, #138 |
| #65 read .atlas/atlas.toml and apply its ignore rules in the w… | Walk | sonnet | m | #60 | #66, #70, #87 |
| #66 classify kind of file and language in one content scan | Walk | sonnet | m | #65 | #67, #68, #74, #96, #103, #125 |
| #67 detect generated, minified and vendored code | Walk | sonnet | m | #66 | #69, #85 |
| #68 discover units from manifests and build the containment tree | Walk | sonnet | m | #66 | #69, #79, #87, #96, #125 |
| #69 symlink, Git LFS, submodule and awkward-path rules | Walk | sonnet | m | #67, #68 | #85 |
| #70 file watcher that batches changes for 50 ms | Walk | sonnet | m | #65 | #82, #141 |
| #71 symbol records and the extraction framework, with Rust | Parse | opus | l | #60 | #72, #73, #74, #79, #103, #125, #138, #140 |
| #72 symbol extraction for TypeScript and JavaScript | Parse | sonnet | m | #71 | #85, #103, #140 |
| #73 symbol extraction for Python | Parse | sonnet | m | #71 | #85, #103, #140 |
| #74 count code lines per file for footprints and the Size lens | Parse | sonnet | s | #66, #71 | #79, #96, #125 |
| #75 let the test-repository fetcher bring history for the M1 r… | Git basics | sonnet | s | nothing | #77, #78, #96 |
| #76 open the repository in process and report its state | Git basics | sonnet | m | #60 | #77, #78, #79, #130 |
| #77 first-commit time of every file for layout order | Git basics | opus | m | #75, #76 | #79, #95, #96, #125 |
| #78 renames between commits feeding identity, and tree reading… | Git basics | opus | m | #61, #75, #76 | #82, #96 |
| #79 cold index driver from walk to stored graph, with progress… | Index pipeline | opus | l | #61, #62, #68, #71, #74, #76, #77 | #80, #81, #82, #83, #125 |
| #80 parse cache keyed by content hash | Parse | sonnet | m | #79 | #82, #141 |
| #81 record and list parse problems per file | Parse | sonnet | s | #79 | #85, #136 |
| #82 incremental updates from watcher batches and branch switches | Index pipeline | opus | l | #63, #64, #70, #78, #79, #80 | #141 |
| #83 the atlas command with atlas index | CLI | sonnet | m | #63, #79 | #84, #85, #95 |
| #84 atlas [path] opens the app, and atlas doctor | CLI | sonnet | m | #83, #136, #137, #145 | nothing |
| #85 golden index snapshots and cross-system determinism on the… | Index pipeline | sonnet | m | #67, #69, #72, #73, #81, #83 | #148 |
| #86 layout model, city arrays and size buckets with 15% hyster… | Layout | sonnet | m | #60 | #87, #88, #89, #97 |
| #87 districts, regions and modules from units and atlas.toml g… | Layout | sonnet | m | #65, #68, #86 | #103, #125 |
| #88 first survey over the real container tree | Layout | opus | m | #86 | #90, #93, #94, #125, #129 |
| #187 annex and hold as the rules for change, and the gate metric that leaves out history moves | Layout | opus | m | #91, #94, #178 | #89 |
| #89 lock file format, personal and shared locks, share layout | Layout | sonnet | m | #86, #187 | #92, #93, #95, #96, #125 |
| #203 map screenshot suite: fixed scenes drawn offscreen, compared with references, gallery kept by CI | Renderer | opus | m | #106, #108, #110 | none |
| #204 Playwright end-to-end tests of the web layer against the mock backend, with screenshots | API | sonnet | m | #123 | none |
| #90 rules for change for files: new, deleted, bucket change, r… | Layout | opus | m | #88 | #91 |
| #91 rules for change for containers: growth, moves, new and em… | Layout | opus | m | #90 | #92, #93, #94, #101, #141 |
| #92 re-survey advice and explicit re-survey with before and af… | Layout | sonnet | s | #89, #91 | nothing |
| #93 determinism suite: byte-identical lock across runs, input … (gate) | Layout | sonnet | s | #88, #89, #91 | #95, #148 |
| #94 history replay engine and the plots-moved stability metric | Layout | opus | m | #88, #91 | #96 |
| #95 layout determinism on the pinned repositories: two cold ru… (gate) | Layout | sonnet | m | #62, #77, #83, #89, #93 | #148 |
| #96 500-commit stability replay on the pinned repositories (gate) | Layout | opus | l | #66, #68, #74, #75, #77, #78, #89, #94 | #148 |
| #97 scene input model, building shapes by kind and per-shape i… | Scene | opus | m | #86 | #98, #99, #100, #101, #103, #104, #125 |
| #98 lenses: Structure and Size, height and colour sets | Scene | sonnet | m | #97 | #101, #103, #135 |
| #99 floor strips from symbols | Scene | sonnet | s | #97 | #103, #107, #111 |
| #100 the five zoom levels with hysteresis, region blocks and sm… | Scene | opus | m | #97 | #111, #112, #115, #129 |
| #101 scene worker and diffs: staged build, updates and lens wri… | Scene | opus | l | #91, #97, #98 | #102, #106, #125, #141 |
| #102 chunk the scene by anchor tile so an update rebuilds one c… | Scene | opus | l | #101 | #118 |
| #103 build scene input from the graph store and the layout | Scene | sonnet | m | #64, #66, #71, #72, #73, #87, #97, #98, #99 | #125 |
| #104 split the renderer into modules; shape meshes and the M1 i… | Renderer | opus | l | #97 | #105, #106, #107, #108, #110 |
| #105 idle stop, frame pacing and the animation clock | Renderer | opus | m | #104 | #106, #114 |
| #106 MapRenderer: one frame loop that applies scene diffs, for … | Renderer | opus | m | #101, #104, #105 | #109, #112, #115, #118, #125, #129 |
| #107 facade floors drawn in the shader from the floor strip table | Renderer | opus | m | #99, #104 | #109, #117, #118 |
| #108 Night and Blueprint themes | Renderer | opus | m | #104 | #113, #117 |
| #109 picking through an id buffer, hover and selection highlight | Renderer | opus | m | #106, #107 | #118, #131 |
| #110 MSDF glyph atlas bake and the in-scene text pass | Renderer | opus | l | #104 | #111 |
| #111 label candidates and greedy placement within 0.5 ms and 60… | Scene | opus | m | #99, #100, #110 | #117, #118 |
| #112 200 ms cross-fade between levels of detail | Renderer | opus | m | #100, #106 | #118 |
| #113 HDR scene target, tone mapping and anti-aliasing | Renderer | opus | m | #108 | #114, #117 |
| #114 bloom and the automatic quality step-down | Renderer | opus | m | #105, #113 | #116, #117, #118 |
| #115 2D mode: flat top-down map with height shown as shade | Renderer | opus | m | #100, #106 | #116, #118, #147 |
| #116 low-power mode | Renderer | sonnet | s | #114, #115 | #118 |
| #117 render comparison along fixed camera paths on the software… | Renderer | sonnet | m | #107, #108, #111, #113, #114 | nothing |
| #118 frame benchmark with the M1 scene features on, against the… | Renderer | sonnet | m | #102, #106, #107, #109, #111, #112, #114, #115, #116 | #148 |
| #119 run Mindwalk, Floorplan, Codemaps and CodeCharta on the te… | Between M0 and M1 | opus | m | nothing | nothing |
| #120 how the native map and the web layer can share a window on… | Between M0 and M1 | opus | l | nothing | nothing |
| #121 atlas-api crate with typed commands, an event stream and g… | API | opus | m | #60 | #122, #123, #124 |
| #122 binary channels for file contents and long lists | API | sonnet | m | #121 | #134, #139, #140, #142 |
| #123 component test harness, API client and a mock backend for … | API | sonnet | s | #121 | #124 |
| #124 session state in Rust, mirrored into one Zustand store | Interface shell | opus | m | #121, #123 | #125, #126, #127 |
| #125 open a repository in the shell: index pipeline wiring, the… | Interface shell | opus | l | #62, #64, #66, #68, #71, #74, #77, #79, #87, #88, #89, #97, #101, #103, #106, #124 | #129, #136, #137, #141 |
| #126 design tokens for Night and Blueprint, and bundled IBM Ple… | Interface shell | sonnet | s | #124 | #127 |
| #127 window layout regions in the overlay arrangement | Interface shell | sonnet | m | #124, #126 | #128, #130, #134, #135, #136, #137, #138 |
| #128 docked arrangement with every region, from the same compon… | Interface shell | opus | m | #127 | nothing |
| #129 navigation and location: fly to a node, jump to a zoom lev… | Interface shell | opus | m | #88, #100, #106, #125 | #130, #131, #134 |
| #130 identity bar with repo name, branch, breadcrumb and zoom l… | Interface shell | sonnet | s | #76, #127, #129 | #147 |
| #131 select and hover with the pointer: click, double-click, em… | Interface shell | opus | m | #109, #129 | #132, #138, #146, #147 |
| #132 keyboard controls: selection keys, focus traversal on the … | Interface shell | opus | m | #131 | #133, #146 |
| #133 trackpad and touch gestures, and tilt that follows zoom | Interface shell | opus | m | #132 | nothing |
| #134 minimap with view frame and compass | Interface shell | sonnet | m | #122, #127, #129 | #147 |
| #135 tool rail with a Lenses panel for Structure and Size, and … | Interface shell | sonnet | s | #98, #127 | #147 |
| #136 status area and the indexing, updating, parse-problem and … | Interface shell | sonnet | m | #81, #125, #127 | #84 |
| #137 first launch: drop a folder, recent repositories and the e… | Interface shell | sonnet | s | #63, #125, #127 | #84 |
| #138 inspector with tabs and the Overview for file and symbol s… | Inspector | sonnet | m | #64, #71, #127, #131 | #139, #143, #146, #147 |
| #139 Overview for module, district and nothing selected | Inspector | sonnet | s | #122, #138 | nothing |
| #140 syntax highlight spans from the tree-sitter grammars for t… | Inspector | sonnet | m | #71, #72, #73, #122 | #143 |
| #141 live updates: the file watcher wired into the open reposit… | Interface shell | opus | m | #70, #80, #82, #91, #101, #125 | #142 |
| #142 read and save files for the code panel, with on-disk chang… | Inspector | opus | m | #122, #141 | #143 |
| #143 Code tab: read a file in CodeMirror 6 with tabs and tree-s… | Inspector | sonnet | m | #138, #140, #142 | #144 |
| #144 Code tab editing: edit, save, unsaved state and files that… | Inspector | opus | m | #143 | nothing |
| #145 editor rows as data and launch templates | Editors | sonnet | s | nothing | #84, #146 |
| #146 Open in editor action (Ctrl/Cmd+Enter) for VS Code | Editors | sonnet | s | #131, #132, #138, #145 | nothing |
| #147 findability test kit for five developers, in 3D and in 2D (gate) | Gate | opus | m | #115, #130, #131, #134, #135, #138 | #148 |
| #148 M1 gate report from determinism, stability and findability… (gate) | Gate | sonnet | m | #85, #93, #95, #96, #118, #147 | nothing |

```mermaid
graph LR
  N60["#60 node ids, kinds, flags, repo paths, metr"]
  N61["#61 identity rules so ids survive renames an"]
  N62["#62 SQLite store with the 18.4 schema, cache"]
  N63["#63 rebuild on schema-version mismatch, sing"]
  N64["#64 in-memory graph as parallel arrays with "]
  N65["#65 read .atlas/atlas.toml and apply its ign"]
  N66["#66 classify kind of file and language in on"]
  N67["#67 detect generated, minified and vendored "]
  N68["#68 discover units from manifests and build "]
  N69["#69 symlink, Git LFS, submodule and awkward-"]
  N70["#70 file watcher that batches changes for 50"]
  N71["#71 symbol records and the extraction framew"]
  N72["#72 symbol extraction for TypeScript and Jav"]
  N73["#73 symbol extraction for Python"]
  N74["#74 count code lines per file for footprints"]
  N75["#75 let the test-repository fetcher bring hi"]
  N76["#76 open the repository in process and repor"]
  N77["#77 first-commit time of every file for layo"]
  N78["#78 renames between commits feeding identity"]
  N79["#79 cold index driver from walk to stored gr"]
  N80["#80 parse cache keyed by content hash"]
  N81["#81 record and list parse problems per file"]
  N82["#82 incremental updates from watcher batches"]
  N83["#83 the atlas command with atlas index"]
  N84["#84 atlas [path] opens the app, and atlas do"]
  N85["#85 golden index snapshots and cross-system "]
  N86["#86 layout model, city arrays and size bucke"]
  N87["#87 districts, regions and modules from unit"]
  N88["#88 first survey over the real container tre"]
  N187["#187 annex and hold as the rules for change"]
  N89["#89 lock file format, personal and shared lo"]
  N203["#203 map screenshot suite"]
  N204["#204 Playwright end-to-end tests of the web"]
  N90["#90 rules for change for files: new, deleted"]
  N91["#91 rules for change for containers: growth,"]
  N92["#92 re-survey advice and explicit re-survey "]
  N93["#93 determinism suite: byte-identical lock a"]
  N94["#94 history replay engine and the plots-move"]
  N95["#95 layout determinism on the pinned reposit"]
  N96["#96 500-commit stability replay on the pinne"]
  N97["#97 scene input model, building shapes by ki"]
  N98["#98 lenses: Structure and Size, height and c"]
  N99["#99 floor strips from symbols"]
  N100["#100 the five zoom levels with hysteresis, re"]
  N101["#101 scene worker and diffs: staged build, up"]
  N102["#102 chunk the scene by anchor tile so an upd"]
  N103["#103 build scene input from the graph store a"]
  N104["#104 split the renderer into modules; shape m"]
  N105["#105 idle stop, frame pacing and the animatio"]
  N106["#106 MapRenderer: one frame loop that applies"]
  N107["#107 facade floors drawn in the shader from t"]
  N108["#108 Night and Blueprint themes"]
  N109["#109 picking through an id buffer, hover and "]
  N110["#110 MSDF glyph atlas bake and the in-scene t"]
  N111["#111 label candidates and greedy placement wi"]
  N112["#112 200 ms cross-fade between levels of deta"]
  N113["#113 HDR scene target, tone mapping and anti-"]
  N114["#114 bloom and the automatic quality step-dow"]
  N115["#115 2D mode: flat top-down map with height s"]
  N116["#116 low-power mode"]
  N117["#117 render comparison along fixed camera pat"]
  N118["#118 frame benchmark with the M1 scene featur"]
  N119["#119 run Mindwalk, Floorplan, Codemaps and Co"]
  N120["#120 how the native map and the web layer can"]
  N121["#121 atlas-api crate with typed commands, an "]
  N122["#122 binary channels for file contents and lo"]
  N123["#123 component test harness, API client and a"]
  N124["#124 session state in Rust, mirrored into one"]
  N125["#125 open a repository in the shell: index pi"]
  N126["#126 design tokens for Night and Blueprint, a"]
  N127["#127 window layout regions in the overlay arr"]
  N128["#128 docked arrangement with every region, fr"]
  N129["#129 navigation and location: fly to a node, "]
  N130["#130 identity bar with repo name, branch, bre"]
  N131["#131 select and hover with the pointer: click"]
  N132["#132 keyboard controls: selection keys, focus"]
  N133["#133 trackpad and touch gestures, and tilt th"]
  N134["#134 minimap with view frame and compass"]
  N135["#135 tool rail with a Lenses panel for Struct"]
  N136["#136 status area and the indexing, updating, "]
  N137["#137 first launch: drop a folder, recent repo"]
  N138["#138 inspector with tabs and the Overview for"]
  N139["#139 Overview for module, district and nothin"]
  N140["#140 syntax highlight spans from the tree-sit"]
  N141["#141 live updates: the file watcher wired int"]
  N142["#142 read and save files for the code panel, "]
  N143["#143 Code tab: read a file in CodeMirror 6 wi"]
  N144["#144 Code tab editing: edit, save, unsaved st"]
  N145["#145 editor rows as data and launch templates"]
  N146["#146 Open in editor action (Ctrl/Cmd+Enter) f"]
  N147["#147 findability test kit for five developers"]
  N148["#148 M1 gate report from determinism, stabili"]
  N60 --> N61
  N60 --> N62
  N62 --> N63
  N62 --> N64
  N60 --> N65
  N65 --> N66
  N66 --> N67
  N66 --> N68
  N67 --> N69
  N68 --> N69
  N65 --> N70
  N60 --> N71
  N71 --> N72
  N71 --> N73
  N66 --> N74
  N71 --> N74
  N60 --> N76
  N75 --> N77
  N76 --> N77
  N61 --> N78
  N75 --> N78
  N76 --> N78
  N61 --> N79
  N62 --> N79
  N68 --> N79
  N71 --> N79
  N74 --> N79
  N76 --> N79
  N77 --> N79
  N79 --> N80
  N79 --> N81
  N63 --> N82
  N64 --> N82
  N70 --> N82
  N78 --> N82
  N79 --> N82
  N80 --> N82
  N63 --> N83
  N79 --> N83
  N83 --> N84
  N136 --> N84
  N137 --> N84
  N145 --> N84
  N67 --> N85
  N69 --> N85
  N72 --> N85
  N73 --> N85
  N81 --> N85
  N83 --> N85
  N60 --> N86
  N65 --> N87
  N68 --> N87
  N86 --> N87
  N86 --> N88
  N86 --> N89
  N187 --> N89
  N88 --> N90
  N90 --> N91
  N89 --> N92
  N91 --> N92
  N88 --> N93
  N89 --> N93
  N91 --> N93
  N88 --> N94
  N91 --> N94
  N62 --> N95
  N77 --> N95
  N83 --> N95
  N89 --> N95
  N93 --> N95
  N66 --> N96
  N68 --> N96
  N74 --> N96
  N75 --> N96
  N77 --> N96
  N78 --> N96
  N89 --> N96
  N94 --> N96
  N86 --> N97
  N97 --> N98
  N97 --> N99
  N97 --> N100
  N91 --> N101
  N97 --> N101
  N98 --> N101
  N101 --> N102
  N64 --> N103
  N66 --> N103
  N71 --> N103
  N72 --> N103
  N73 --> N103
  N87 --> N103
  N97 --> N103
  N98 --> N103
  N99 --> N103
  N97 --> N104
  N104 --> N105
  N101 --> N106
  N104 --> N106
  N105 --> N106
  N99 --> N107
  N104 --> N107
  N104 --> N108
  N106 --> N109
  N107 --> N109
  N104 --> N110
  N99 --> N111
  N100 --> N111
  N110 --> N111
  N100 --> N112
  N106 --> N112
  N108 --> N113
  N105 --> N114
  N113 --> N114
  N100 --> N115
  N106 --> N115
  N114 --> N116
  N115 --> N116
  N107 --> N117
  N108 --> N117
  N111 --> N117
  N113 --> N117
  N114 --> N117
  N102 --> N118
  N106 --> N118
  N107 --> N118
  N109 --> N118
  N111 --> N118
  N112 --> N118
  N114 --> N118
  N115 --> N118
  N116 --> N118
  N60 --> N121
  N121 --> N122
  N121 --> N123
  N121 --> N124
  N123 --> N124
  N123 --> N204
  N62 --> N125
  N64 --> N125
  N66 --> N125
  N68 --> N125
  N71 --> N125
  N74 --> N125
  N77 --> N125
  N79 --> N125
  N87 --> N125
  N88 --> N125
  N89 --> N125
  N97 --> N125
  N101 --> N125
  N103 --> N125
  N106 --> N125
  N124 --> N125
  N124 --> N126
  N124 --> N127
  N126 --> N127
  N127 --> N128
  N88 --> N129
  N100 --> N129
  N106 --> N129
  N125 --> N129
  N76 --> N130
  N127 --> N130
  N129 --> N130
  N109 --> N131
  N129 --> N131
  N131 --> N132
  N132 --> N133
  N122 --> N134
  N127 --> N134
  N129 --> N134
  N98 --> N135
  N127 --> N135
  N81 --> N136
  N125 --> N136
  N127 --> N136
  N63 --> N137
  N125 --> N137
  N127 --> N137
  N64 --> N138
  N71 --> N138
  N127 --> N138
  N131 --> N138
  N122 --> N139
  N138 --> N139
  N71 --> N140
  N72 --> N140
  N73 --> N140
  N122 --> N140
  N70 --> N141
  N80 --> N141
  N82 --> N141
  N91 --> N141
  N101 --> N141
  N125 --> N141
  N122 --> N142
  N141 --> N142
  N138 --> N143
  N140 --> N143
  N142 --> N143
  N143 --> N144
  N131 --> N146
  N132 --> N146
  N138 --> N146
  N145 --> N146
  N115 --> N147
  N130 --> N147
  N131 --> N147
  N134 --> N147
  N135 --> N147
  N138 --> N147
  N85 --> N148
  N93 --> N148
  N95 --> N148
  N96 --> N148
  N118 --> N148
  N147 --> N148
```

Waves by dependency depth (at most three story sessions at once; never two stories in one area together unless both are `parallel-safe`; `atlas-app/src/shell.rs` is shared by #105, #106 and the interface shell stories, so those run one at a time):

1. #60, #75, #119, #120, #145
2. #61, #62, #65, #71, #76, #86, #121
3. #63, #64, #66, #70, #72, #73, #77, #78, #88, #89, #97, #122, #123
4. #67, #68, #74, #90, #98, #99, #100, #104, #124, #140
5. #69, #79, #87, #91, #105, #107, #108, #110, #126
6. #80, #81, #83, #92, #93, #94, #101, #103, #111, #113, #127
7. #82, #85, #95, #96, #102, #106, #114, #128, #135
8. #109, #112, #115, #117, #125
9. #116, #129, #136, #137, #141
10. #84, #118, #130, #131, #134, #142
11. #132, #138
12. #133, #139, #143, #146, #147
13. #144, #148

Longest chain (13 stories): #60, #86, #88, #90, #91, #101, #106, #125, #129, #131, #138, #143, #144.

Ready at the start (nothing blocks them): #60, #75, #119, #120, #145.

## M2 Links: back end

Issues #296 to #317, written 2026-12-13 under decision 0037 (the M2 back end starts before the M1 gate). The interface half of M2 is written after the M1 gate. Overview, shared-file overlaps and start order: `m2-backend.md`. Open questions: `m2-open-questions.md`.

| Story | Epic | Model | Size | Blocked by | Blocks |
| --- | --- | --- | --- | --- | --- |
| #296 store schema 3 and shared types for links: reference record… | Links store | opus | l | nothing | #297, #298, #300, #308, #314, #315 |
| #297 in-memory edges: file-level projection on load and an incre… | Links store | opus | m | #296 | #306, #312 |
| #298 reference extraction: the framework, the parse cache format… | References | opus | l | #296 | #299, #301, #302, #308, #315 |
| #299 references for TypeScript, JavaScript and Python | References | sonnet | l | #298 | #303, #304 |
| #300 resolver core in atlas-resolve: symbol table, the language … | Resolver | opus | m | #296 | #301, #302, #303, #304 |
| #301 the resolve stage of the cold index, `atlas index --links`,… | Resolver | opus | m | #298, #300 | #306, #309, #312 |
| #302 Rust resolver: module trees, `use` paths, crates of the wor… | Resolver | opus | l | #298, #300 | #305 |
| #303 TypeScript and JavaScript resolver: relative imports, path … | Resolver | opus | l | #299, #300 | #305 |
| #304 Python resolver: packages, relative imports, source roots a… | Resolver | sonnet | m | #299, #300 | #305 |
| #305 method calls through the receiver's declared type, and inte… | Resolver | opus | l | #302, #303, #304 | #317 |
| #306 incremental re-resolution after a save: the changed file, i… | Resolver | opus | l | #297, #301 | #317 |
| #307 produce SCIP indexes for the TypeScript, Python and Rust te… | SCIP | sonnet | m | nothing | nothing |
| #308 resolution accuracy harness: read a SCIP index, derive grou… | SCIP | opus | l | #296, #298 | #309 |
| #309 SCIP import: definitions and references from an index file … | SCIP | sonnet | m | #301, #308 | #317 |
| #310 blast radius and path between over the in-memory graph, a s… | Graph queries | sonnet | m | nothing | #311 |
| #311 reach and landmarks, fan-in and fan-out, hubs, and cycles b… | Graph queries | opus | l | #310 | #312 |
| #312 unused code, the measure stage that stores graph metrics, a… | Graph queries | sonnet | l | #297, #301, #311 | #317 |
| #313 history walk with per-file line changes and authors, files … | Git history | opus | l | nothing | #314 |
| #314 store git history: history rows, authors, blame, age and ch… | Git history | sonnet | m | #296, #313 | #317 |
| #315 full-text index: words per symbol from the parse, the FTS5 … | Search | opus | l | #296, #298 | #317 |
| #316 fuzzy name search over files and symbols, ranked by reach | Search | opus | m | nothing | nothing |
| #317 golden link snapshots of the four test repositories, determ… | Gate | sonnet | m | #305, #306, #309, #312, #314, #315 | nothing |
| #347 topic search back end: the shipped topic table, .atlas/topics.toml, evidence queries and a merged result with reasons | Search | opus | m | #315 | nothing |
| #348 highlight set: light a set of buildings in their lens colour and dim the rest (waits for the M1 gate) | M2 interface | opus | m | M1 gate | nothing |
| #365 teaching tasks in the findability kit: explain, front door, where to change, predict, recall | Gate | opus | m | nothing | nothing |
| #366 computed briefing and first-tour data: what it is, parts with purpose lines, front door, landmarks, architecture documents | Graph queries | opus | l | #301 | #367 |
| #367 first open: the short briefing, the first-view rule and the "Show me around" tour (waits for the M1 gate) | M2 interface | opus | l | M1 gate, #366, #348 | #368 |
| #368 feature introductions at first contact, and a review of merged features against the three levels (waits for the M1 gate) | M2 interface | sonnet | m | M1 gate, #367 | nothing |

## M2 interface, M3 to M6

Detailed when each milestone is next. See `backlog.md`.
