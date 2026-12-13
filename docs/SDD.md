# Atlas software design document

Dec 11, 2026 · Jon Kloss

Exported from the working design document. This file is the source of truth for the build. Changes go through a decision record and Jon's sign-off.

## 1. Summary

Atlas turns any code repository into one continuous 3D city map that a developer can fly through, question, and jump from straight into their editor. It is a desktop app with a Rust core, a native Rust renderer and a Tauri interface, and it runs entirely on the developer's machine.

What it must do, in priority order:

1. **Show where you are.** At every zoom level the screen names the system, module, file and function under the cursor.
2. **Show what talks to what.** Imports, calls, data stores, network hops and events are all visible, with direction and volume.
3. **Show what happens when things go wrong.** Error paths, unhandled cases and risky code are first-class, not an afterthought.
4. **Teach.** A newcomer gets a briefing, guided tours and plain-language answers that always point at real code.
5. **Stay fast.** A 50-file project and a 1,000,000-file monorepo both hold 60 frames per second.

### Design rules

These settle arguments. When a feature conflicts with a rule, the rule wins.

- **The map is computed, never drawn by AI.** The same commit, the same .atlas folder and the same Atlas version produce the same map, byte for byte.
- **Geography is stable.** Code keeps its place between sessions, commits and teammates. New code appears next to its neighbours.
- **Every mark means something.** If a shape, colour, height or stripe is on screen, the legend can say what it measures.
- **The screen budget is fixed.** The renderer draws a bounded number of objects however large the repo is. Detail arrives as you zoom.
- **Every claim links to code.** AI answers, summaries and warnings cite file and line, or they are not shown.
- **Local first.** Atlas never runs project code and sends nothing off the machine unless the user turns AI on.
- **Useful with AI off.** Structure, connections, flows, failure paths and history are all deterministic.
- **3D has to earn it.** A flat 2D mode ships with the same data, for people and machines that prefer it.

"Atlas" is a working name. It is crowded in software, so the final name needs a trademark check before any public release.

## 2. Decisions at a glance

Every major call is made here so nothing downstream is left open. All rows were confirmed on 11 December 2026.

| Area | Decision | Why |
| --- | --- | --- |
| Form | Desktop app plus a command-line tool (`atlas`) for macOS, Windows and Linux | Code stays on the machine, full GPU access, works offline |
| Languages | Rust for the core, indexer, graph and renderer. TypeScript for the interface only | Speed where it counts, and the best interface tooling where it shows |
| Parsing | tree-sitter for every language. Compiler-grade data is imported from SCIP indexes when the user has them | Fast, tolerant of broken code, and never executes the project |
| Rendering | A custom Rust renderer on wgpu that draws the map straight to the window | Runs on Metal, DirectX 12 and Vulkan, and compiles to WebAssembly for the snapshot viewer |
| Interface | Tauri 2. Web panels in a transparent layer over the natively rendered map | The best-looking interface available to a Rust app, without putting the map inside a webview |
| Interface stack | TypeScript, React, Vite, CodeMirror 6 | Mature, well known, and enough for a polished, animated interface |
| Storage | One SQLite file per repo in the OS cache folder. Team-shared files live in `.atlas/` inside the repo | Simple, fast, inspectable, easy to delete |
| Git | gitoxide (`gix`) in process, with `git2` as a fallback | No shelling out, no dependency on an installed git |
| Metaphor | A city on a flat plane with height | 3D impact without objects hiding each other |
| Footprint | File size | The steadiest property, so the ground plan rarely changes |
| Height | The active lens. Default: how much of the codebase depends on the file | The skyline shows what matters, and changes with the question asked |
| Layout | Ordered grid packing with reserved slack (section 4.3), pinned by `.atlas/layout.lock` | Stable geography that a whole team shares |
| Zoom | Five levels: Systems, Modules, Files, Symbols, Code | Matches how developers already think about scope |
| Connections | Bundled by default, exact on focus, each with a confidence level | Avoids hairballs and never overstates what static analysis knows |
| Built-in code view | Editable in 1.0 through CodeMirror. No language-server features | Quick edits without leaving the map. Completion and refactoring stay in the user's editor |
| AI | Off until the user connects a provider. Bring your own key, or point at a local model | Privacy, no running cost for us, and the app must stand without it |
| AI retrieval | The code graph plus full-text search. No vector database in 1.0 | The graph already knows what is related. Embeddings are added only if answers prove weak |
| Project code | Never executed. No build scripts, no language servers started | Safe to open an untrusted repo |
| Accounts and cloud | None in 1.0 | Nothing to sign up for, nothing to breach |
| Telemetry | Off by default, opt-in only | Trust |
| Languages analysed at 1.0 | TypeScript and JavaScript, Python, Rust, Go, C#, Java, C and C++ in full. Everything else at reduced depth | Covers most web apps, services, libraries and game engines |
| Licence and price | Open-source core under Apache-2.0, free. Paid team features later: hosted snapshots, pull request bot | Developers will not point a closed tool at private code they cannot audit |
| Name | "Atlas" as a working name | Needs a trademark check before public release |

### Out of scope for 1.0

- Language-server features such as completion, rename and refactoring, and any code generation.
- Live production monitoring. Atlas imports traces and error reports but does not collect them.
- Multi-user real-time collaboration.
- Mobile apps. The snapshot viewer works in a phone browser, read-only.

## 3. Who it is for

Atlas serves anyone who has to understand code they did not write, or no longer remember writing.

| Person | Situation | What they need first |
| --- | --- | --- |
| New team member | First week on an existing codebase | A briefing, a tour, and a safe place to start reading |
| Experienced developer | Working in an unfamiliar corner, or reviewing a pull request | What this touches and what breaks if it changes |
| Tech lead or architect | Watching structure, hotspots and ownership drift | Lenses, cycles, boundaries, change over time |
| Solo builder | Shipped an app with heavy AI help and cannot explain how it works | Plain-language explanation tied to real code |
| Student | Learning how real software is put together | Tours, glossary, flows they can replay |
| Agent supervisor | Running one or more coding agents | Where each agent is, what it read, what it changed |
| Open-source maintainer | Onboarding drive-by contributors | A shareable map and committed tours |

### The questions Atlas must answer

Every feature in this document exists to answer one of these. A feature that answers none is cut.

1. Where am I, and what is this?
2. Where does a given thing happen?
3. What happens, step by step, when a user does something?
4. What talks to what?
5. What breaks if I change this?
6. What can go wrong here, and is it handled?
7. Where should I start reading?
8. What changed, and is the change risky?
9. Who knows this code?

## 4. The map

The repository is drawn as a city: districts hold neighbourhoods, neighbourhoods hold buildings, and buildings have floors. Each of those is a real level of the code, and each visual property measures one thing.

### 4.1 What every mark means

| On screen | Represents | What it encodes |
| --- | --- | --- |
| District (plate, walled when deployable) | A top-level unit: an app, service, package or crate | Plate colour names the unit. A wall means the unit is deployable and runs as its own process |
| Neighbourhood (inner plate) | A module or directory | Position only |
| Building | One file | Footprint = size. Height = the active lens. Colour = the active lens. Shape = kind of file |
| Floor (band on the facade) | One symbol: function, method, class, type | Band height = symbol length. A lit band is part of the current highlight |
| Beacon (light beam) | An entry point lives here | Colour = kind of entry point |
| Dock (outside the wall) | An external dependency or outside service | Size = how many files use it |
| Ribbon or arc | A connection | Width = count. Colour = kind. Moving pulses = direction. Dashed = uncertain |
| Ghost (wireframe) | Generated or vendored code | Collapsed by default |
| Pin | A note, bookmark, "you are here", or an agent | Colour = owner |
| Fog | Not yet visited | Learning mode only |

**Building shapes by kind**

| Shape | Kind of file |
| --- | --- |
| Tower | Source code, including shaders (GLSL, HLSL, WGSL) |
| Tower with hatched roof | Tests |
| Hall (low and wide) | Data definitions: schemas, models, migrations |
| Tile (flat) | Configuration and manifests, including dependency lists such as `requirements.txt` |
| Drum (cylinder) | Assets: images, audio, 3D models, scenes |
| Slab | Documentation |
| Ghost | Generated or vendored |

**Footprint.** Non-blank, non-comment lines for text files, bytes for assets. Each file falls into one of eight size buckets, listed in section 4.3, so small edits never move a wall.

**Height.** Set by the active lens. One height unit is the side of one ground cell. For a lens value v, height = 1 + 39 x ln(1 + v) / ln(1 + p99), capped at 40, where p99 is the 99th percentile of that value across the repo's files. Tiles and slabs ignore lens height and stay half a unit tall. Their colour still follows the lens.

**Reach.** The default height measure. A file's reach is the number of other non-test files that depend on it, directly or through other files, following dependency edges (section 6.1) at Likely confidence or better. The ten files with the highest reach are the landmarks. Ties break by path.

**Floors are real.** The stripes on a facade are the file's symbols in source order, with the first symbol at the top. Methods are floors grouped under their class, with a heavier line between classes. A file with no symbols has a plain facade. The demo's decorative stripes are replaced by this.

**Kind of file.** Decided in this order, and the first match wins:

1. An override in `atlas.toml`.
2. Generated or vendored, by the rules in section 21.
3. Test, by path (`test`, `tests`, `__tests__` or `spec` folders, `*_test.*`, `*.test.*`, `*.spec.*`, `test_*.py`) or by a test attribute or test-framework import in the file.
4. Documentation, configuration, asset or data definition, by file extension and adapter rules.
5. Otherwise, source.

**Districts.** Every unit is a district. Files outside any unit are grouped by top-level folder into plain districts. If the repo has a single unit, its first-level modules become the districts. If it has more than 24 units, units are grouped by top-level folder into regions, and Systems level shows regions first.

**Docks.** One per direct dependency declared in a manifest, and one per outside service found by adapters. The 30 most used are drawn individually. The rest are grouped into one dock per package ecosystem.

### 4.2 Zoom levels

Zoom is continuous. The level in force is decided by how large things appear on screen, with 10% hysteresis so a level never flickers at its boundary. A level stays in force for at least 200 ms before the next switch. A switch cross-fades over 200 ms with no loading screen.

| From | To | Switches when |
| --- | --- | --- |
| Systems | Modules | The district under the screen centre is wider than half the view's shorter side |
| Modules | Files | The median building in view is wider than 28 pixels |
| Files | Symbols | The building nearest the centre is wider than 240 pixels |
| Symbols | Code | That building's facade is taller than 70% of the view |

What each level shows:

| Level | In view | You see | Labels | Connections shown |
| --- | --- | --- | --- | --- |
| 1 Systems | Whole repo | Districts, docks, landmarks | District names, top 10 landmarks | Highways between districts |
| 2 Modules | One district | Neighbourhoods, buildings as blocks | Module names | Highways between modules |
| 3 Files | One neighbourhood | Individual buildings | File names | Bundles, plus exact arcs for the focused file |
| 4 Symbols | A few buildings | Floors | Symbol names | Call arcs from floor to floor |
| 5 Code | One building | Each floor shows its signature. The code panel opens at the symbol in view | Line numbers | Calls from the selected line |

Small projects skip levels. Under 30 files, the map opens at Files. A single file opens at Symbols, and its functions become the city. The automatic opening of the code panel at Code level can be turned off in settings.

### 4.3 Layout rules

Layout is what makes the map learnable, so it is specified exactly. It has two parts: a first survey that places everything, and rules for change that move as little as possible afterwards.

**The grid.** The ground is a grid of square cells. One cell is the footprint of the smallest file and is also the unit of height. Every plot is a square of whole cells.

| Bucket | Lines of code | Asset size | Plot, in cells |
| --- | --- | --- | --- |
| 0 | Up to 25 | Up to 4 KB | 1 x 1 |
| 1 | 26 to 50 | Up to 16 KB | 2 x 2 |
| 2 | 51 to 100 | Up to 64 KB | 3 x 3 |
| 3 | 101 to 200 | Up to 256 KB | 4 x 4 |
| 4 | 201 to 400 | Up to 1 MB | 5 x 5 |
| 5 | 401 to 800 | Up to 4 MB | 6 x 6 |
| 6 | 801 to 1,600 | Up to 16 MB | 7 x 7 |
| 7 | Over 1,600 | Over 16 MB | 8 x 8 |

A file changes bucket only after passing a boundary by 15%. Buildings are drawn inset from their plot edge by 12% of the plot side, which gives the streets.

**First survey.** Run once per repository, and again only on an explicit re-survey.

1. **Order.** The children of every container are sorted by first-commit time, then by path. Districts are sorted first by role: clients and apps, then services, libraries, data, and infrastructure and tooling.
2. **Size.** A container's width in cells is the square root of 1.12 times the total area of its children, rounded up, and never less than its widest child. That leaves at least 12% of the container free.
3. **Pack.** Children are placed in order. Each goes to the northernmost free position where it fits, and the westernmost of those. At city level the rule is turned a quarter: westernmost first, then northernmost, so the role order reads west to east.
4. **Recurse.** A module is packed from its files, a district from its modules, the city from its districts. A container counts as a rectangle one cell larger on every side than its contents, which draws its border.

**Rules for change.** Applied on every update, in this order.

1. **A new file** takes the free position that fits it and lies closest to the plot of the sibling just before it in the order. Distance is measured between centres, and ties go north-west.
2. **A deleted file** frees its plot.
3. **A file that changes bucket** grows in place when the cells to its east and south are free, and always shrinks in place. Otherwise it keeps its plot and its old footprint until it can grow in place or the next re-survey.
4. **A container with no room** grows south by whole rows when the cells south of it in its parent are free. Otherwise it keeps its place and gains an annex: a second rectangle, placed in its parent by rule 1 as if it were the next child after the container, with room for the new plot and at least a quarter of the container's area. A parent with no room for the annex follows the same rule. An annex is drawn as part of its container and goes when it is empty. The city can always grow.
5. **A rename or move** inside one container keeps its plot. A move to another container is a deletion and a new file, animated as one trip.

**Lock file.** Every plot is recorded as one line: node id, column, row, bucket. Every annex is recorded as one line: annex id, container id, column, row, width, height. By default the lock lives in the personal cache. "Share layout" writes it to `.atlas/layout.lock` so the whole team sees one geography, and a lock in the repo always wins. Without a shared lock, two clones produce the same map only on the same Atlas version.

**Re-survey.** Atlas offers a re-survey, with a before and after preview, when any container is more than 40% empty, when more than 10% of plots have moved since the last survey, when any container has more than one annex (or annexes make up more than 10% of the city's container area), or when more than 10% of buildings are drawn smaller than their size. It never re-surveys on its own. The two annex and footprint thresholds are a first guess (decision 0030) and are tuned once annexes have been seen on screen.

`.atlas/atlas.toml` can group directories into custom districts, rename them, and pin their order.

### 4.4 Look and motion

- **Night theme (default).** Near-black navy ground, dark glass buildings, rims and floors glowing in the lens colour, soft bloom.
- **Blueprint theme.** Off-white ground, ink outlines, flat fills. For bright rooms, printing and screenshots in documents.
- **Typeface.** IBM Plex Sans for interface text and IBM Plex Mono for paths and code, both bundled.
- **Motion carries data or it is removed.** Pulses on a ribbon show direction. Camera flights last at most 900 ms. Data changes tween over 400 ms. The city rises from the ground once per session and can be skipped.

**Design tokens**

| Token | Night | Blueprint |
| --- | --- | --- |
| Ground | #070B18 | #F4F1EA |
| Panel | #0F172B at 90% opacity | #FFFFFF at 92% opacity |
| Text | #E9EFFB | #1B2433 |
| Quiet text | #93A3C4 | #5B6678 |
| Accent: selection and flows | #FFB84D | #B8660A |
| Depends on | #5CC8FF | #0072B2 |
| Used by, and risk | #FF7A6B | #D55E00 |
| Handled, and good | #3FD0B0 | #009E73 |

Categories such as districts, owners and languages use the Okabe-Ito colours, chosen because they stay distinct under colour blindness: #E69F00, #56B4E9, #009E73, #F0E442, #0072B2, #D55E00, #CC79A7, and #9AA3B2 in place of black. A ninth or later category reuses the set at 60% saturation and always carries a text label.

## 5. Any kind of software

One model describes every project, and a detected archetype decides what to emphasise. A game, a web app and a library all become the same kinds of nodes and edges, with different landmarks.

### 5.1 The universal model

**Nodes**

| Node | Examples |
| --- | --- |
| Unit | npm package, Cargo crate, Go module, .NET project, Unity or Godot project, a service with its own Dockerfile |
| Module | Directory, namespace, Python package |
| File | Source, test, config, schema, asset, doc |
| Symbol | Function, method, class, struct, trait, interface, enum, constant |
| Entry point | `main`, HTTP route, CLI command, event handler, scheduled job, exported API, game-loop callback, test |
| External | Third-party package, database, queue, outside HTTP API, operating system or engine API |
| Resource | Database table, message topic, environment variable, feature flag |

**Edges** are listed in section 6.

**Identity.** Every node gets a 64-bit id when it is first seen: the xxHash3 of its repo-relative path, qualified name and kind. The id is then stored and never recomputed. When git reports a rename, or a file reappears with the same content hash under a new path, the id moves with it. Plots, notes, tours and bookmarks all point at ids, so they survive renames.

**Address.** The human form is `atlas://<repo-id>/<path>#<symbol>`. The repo id is the `id` set in `atlas.toml`, otherwise the host and path of the `origin` remote, otherwise the folder name.

### 5.2 Archetypes

Atlas detects the archetype of each unit from manifests and structure. A monorepo holds several. The user can override any of them in `atlas.toml`.

| Archetype | Detected from | Entry points | Emphasis on the map |
| --- | --- | --- | --- |
| Web front end | Framework config, routes or pages folder | Routes, pages | Screens as landmarks, state stores, API calls leaving the district |
| Service or API | Server framework, route definitions | HTTP and RPC routes, consumers, jobs | Routes as beacons, data stores as docks, calls between services |
| Library or SDK | Package manifest with no executable | Exported public API | Public surface on the district edge, internals behind it, examples outside |
| Game | Engine project files, scenes, an ECS or game loop | Loop callbacks, scene load, input handlers | Scenes and assets as drums, systems and components, frame phases as flows |
| Command-line tool | Binary target, argument parser | Commands and subcommands | One gate per command |
| Mobile app | Platform project files | Screens, deep links, lifecycle hooks | Navigation graph between screens |
| Data or ML pipeline | Notebooks, DAG definitions, training scripts | Pipeline stages, notebooks | Stages in order, datasets as docks |
| Embedded or firmware | Linker scripts, HAL, target configs | Reset vector, interrupt handlers, tasks | Interrupts as beacons, hardware as docks, per-target variants |
| Infrastructure as code | Terraform, Kubernetes, CI files | Pipelines, deploy targets | Resources as halls, what deploys what |

**How units are found.** A unit is any folder that holds one of these: `package.json`, `Cargo.toml`, `go.mod`, a `.csproj` file, `pom.xml`, `build.gradle`, `pyproject.toml`, `setup.py`, a CMake target, `project.godot`, a Unity `ProjectSettings` folder, or a `.uproject` file. A unit nested inside another is its own district, and the outer unit keeps the rest. A unit is deployable when it builds something that runs: a binary target, a `main` package, a start script, a Dockerfile, or an engine project.

**How the archetype is chosen.** Rules are checked in this order and the first match wins: game, mobile app, web front end, service or API, command-line tool, data or ML pipeline, embedded or firmware, infrastructure as code. A unit that matches none is a library when it is not deployable, and generic when it is. Each rule is a list of files and imports to look for, shipped as data beside the adapters.

**Games in detail.** Scene and prefab files are parsed for script and asset references, so the map shows which scripts a scene loads and which assets a script needs. Engine callbacks such as `Update`, `_process` and system schedules are treated as entry points and grouped into frame phases: input, update, physics, render. Binary asset formats that cannot be read are shown at file level only, and the inspector says so.

**Libraries in detail.** Exported symbols form the public surface. The Public API lens colours them, and blast radius separates internal breakage from breakage visible to users of the library.

### 5.3 Language support

| Tier | Depth | Languages |
| --- | --- | --- |
| 1, at 1.0 | Symbols, imports, calls, entry points, error paths, framework adapters | TypeScript, JavaScript, Python, Rust, Go, C#, Java, C, C++ |
| 2, after 1.0 | Symbols, imports, calls by name | Kotlin, Swift, Ruby, PHP, GDScript, Lua, Dart, Scala, Elixir, Zig |
| 3, always | Outline from a tree-sitter grammar when one exists, otherwise file level | Everything else |

Non-code formats read at 1.0: SQL, GraphQL, Protobuf, OpenAPI, Dockerfile, Terraform, YAML, JSON, TOML, GLSL, HLSL, WGSL, Unity scene and prefab YAML, Godot `.tscn` and `.tres`.

### 5.4 Adapters

Frameworks hide connections that plain parsing cannot see: routes, dependency injection, ORMs, message buses. An adapter is a small rule file that teaches Atlas one framework.

- An adapter is a TOML file plus tree-sitter queries. No compiled code, so the community can add them.
- Each adapter can declare entry points, resources, and edges such as "this handler serves this route" or "this model maps to this table".
- Adapters shipped at 1.0: Express, Fastify, Next.js, React Router, FastAPI, Flask, Django, Axum, Actix, Gin, net/http, ASP.NET Core, Spring, Entity Framework, SQLAlchemy, Prisma, Diesel, sqlx, Kafka clients, Redis clients, common HTTP clients, clap, Cobra, Click, Unity, Godot, Bevy.
- HTTP calls are matched to routes across services by method and path template, so a front-end `fetch` connects to the handler that serves it.

**Adapter format.** One TOML file names the framework, how to detect it, and the queries to run. Query captures use fixed names: `@handler`, `@method`, `@path`, `@name`, `@resource`, `@target`.

```toml
[adapter]
name = "express"
language = "typescript"
detect = { import = "express" }

[[entry_point]]
kind = "http_route"
query = "express_routes.scm"   # captures @method @path @handler

[[edge]]
kind = "sends"
query = "fetch_calls.scm"      # captures @method @path
match = "http_route"
```

**Route matching.** Path parameters in any style (`:id`, `{id}`, `<id>`, `[id]`) are treated as wildcards. A call matches a route when the methods are equal and the path segments match from the right, so a base URL prefix does not matter. One match is recorded as Likely. Several are all recorded as Possible.

## 6. What talks to what

Every relationship between two pieces of code is an edge with a kind, a direction, a count and a confidence. The map shows them bundled when you are far away and exact when you focus.

### 6.1 Edge kinds

| Kind | Meaning | Found by | Colour family |
| --- | --- | --- | --- |
| Imports | File A depends on file B | Import and include statements | Blue |
| Calls | Symbol A invokes symbol B | Call expressions resolved to definitions | Cyan |
| Uses type | A refers to a type defined in B | Type references | Slate |
| Inherits | A extends or implements B | Class and trait declarations | Violet |
| Reads, writes | Code touches a table, file or cache | Adapters, SQL in strings, ORM models | Orange |
| Sends, receives | HTTP, RPC, queue or event traffic | Adapters, route matching, topic names | Amber |
| Loads | Code or a scene pulls in an asset | Asset paths, scene files | Green |
| Configured by | Code reads an environment variable or flag | Config access calls | Grey |
| Tests | A test exercises a subject | Imports from test files, naming | Teal |
| Generates | A generator produces a file | Headers in generated files, build config | Dotted grey |
| Changes with | Two files are committed together often | Git history, at least 5 shared commits and 30% overlap | Pink, History lens only |

**Dependency edges** means imports, calls, uses type and inherits. Reach, blast radius, cycles and unused code are all computed over these four kinds.

**Changes with** is computed over the whole history, skipping commits that touch more than 50 files. Two files qualify when they share at least 5 commits, and those shared commits are at least 30% of the commits of the less-changed file.

### 6.2 Confidence

Static analysis without a compiler is sometimes guessing, and the map says so.

| Level | Source | Drawn | Counted in blast radius |
| --- | --- | --- | --- |
| Exact | Imported SCIP index | Solid | Yes |
| Resolved | Atlas followed imports and scopes to one definition | Solid | Yes |
| Likely | A unique name match, or an adapter rule | Solid, thinner | Yes |
| Possible | Several candidates, dynamic dispatch, reflection | Dashed | Off by default, one toggle to include |

### 6.3 Bundling

- At Systems and Modules level, all edges between two containers merge into one highway. Width is the count on a log scale.
- Edges route along the containment tree, so highways leave a district through shared exits and do not cross buildings.
- Hubs are tamed. A file that more than 5% of non-test files depend on, with a floor of 20 files, gets a hub badge, and its edges leave the default bundles. One click shows them.
- The screen never holds more than 150 ribbons. Past that, the weakest merge upward.

### 6.4 Boundaries

A wall surrounds each deployable unit: a unit that runs as its own process, as defined in section 5.2. Library units have no wall, because they run inside whichever process uses them.

- A **bridge** is a sends, receives, reads or writes edge that leaves a deployable, either to another deployable or to a dock. It is drawn brighter, with a marker where it crosses the wall. Bridges are where latency and failure live.
- The inspector lists every bridge for the selected district with its protocol and the route, topic or table used.
- `atlas.toml` can mark a unit as deployable or not when detection gets it wrong.

### 6.5 Tools built on edges

| Tool | What it does |
| --- | --- |
| Focus | Select anything to light its inbound and outbound edges and dim the rest |
| Blast radius | Everything that depends on the selection, to a chosen depth (default 2), with counts per district and an exportable list |
| Path between | Pick two nodes and see the shortest dependency paths that link them |
| Cycles | Every import cycle between files and between modules, drawn as a closed loop, ranked by size |
| Unused | Symbols and files with no inbound dependency edge that are not exported, not entry points and not named by an adapter. Shown as "possibly unused" when only Possible edges point at them |
| Connections tab | A plain list of everything in and out of the selection, grouped by kind, each row a jump to code |

## 7. Flows

A flow is one behaviour traced from its entry point to its last effect, played back as a pulse moving through the city. It answers "what happens when a user does this?".

### 7.1 Where flows come from

| Source | How | Label in the UI |
| --- | --- | --- |
| Derived | Atlas walks the call graph from an entry point | "Possible path" |
| Recorded | The user imports a runtime trace: OpenTelemetry JSON, a Chrome trace, or a pasted stack trace | "Recorded on" plus the date |
| Authored | A person or a tour saves a hand-picked path | "Saved by" plus the author |

A derived flow is never presented as what actually ran. Only a recorded flow can claim that.

Recorded spans and frames are matched to symbols by file, function and line when the trace carries them. A span that has only a name is matched by name and marked Possible.

### 7.2 The entry-point catalogue

The Flows panel lists every entry point found, grouped by kind: routes, commands, event handlers, scheduled jobs, public API functions, game-loop phases, tests. Picking one starts its flow. Search filters the list.

### 7.3 How a derived flow is built

1. Start at the entry point's symbol.
2. List its calls in source order.
3. Fold trivial callees into the current step: a callee whose body is five lines or fewer and calls nothing outside its own file, or one an adapter marks as logging.
4. Of the remaining callees, the one whose own call tree contains the most symbols becomes the next step on the spine. Hubs are never chosen.
5. The other callees become a branch point on the current step, shown as a fork with a count. One click expands a branch into its own spine.
6. Repeat from step 2. Stop at a symbol with no remaining callees, at a dock, at 40 steps, or when a symbol repeats.

### 7.4 Playback

- **Transport.** Play, pause, step forward, step back, speed (0.5x to 4x), replay. At 1x a step takes 1.2 seconds of travel and 1.1 seconds of pause.
- **Camera.** Follows the pulse by default. Any manual move releases the camera until "Follow" is pressed.
- **Step card.** Shows the step number, file and symbol, the exact line, a one-line description, and the arguments passed by name and type. The description is the AI summary when one exists, otherwise the first sentence of the doc comment, otherwise the signature.
- **Boundary steps.** A hop across a process wall is called out: "Leaves the API. HTTP POST to payments".
- **Failure branches.** Each step lists what can fail there and where the error goes (section 8).
- **Jump to code.** Every step opens at its line in the code panel or the user's editor.

### 7.5 Sequence view

One toggle flattens a flow into a 2D sequence diagram with a lane per district. It exports as Mermaid, SVG or PNG for docs and pull requests.

## 8. When things go wrong

Atlas maps failure as carefully as success: where errors start, where they travel, where they are caught, and where nothing catches them. This is the Failure view, one click from any selection.

### 8.1 The error graph

A second graph sits on top of the call graph.

| Node | Detected from |
| --- | --- |
| Error source | `throw`, `raise`, `panic!`, `return Err`, error returns in Go, failed assertions, calls to externals that can fail |
| Error carrier | Propagation: `?`, rethrow, returned error values, rejected promises |
| Error sink | `catch`, `except`, `match` on an error, recovery handlers, error middleware |
| Dead end | An error with no sink on any path: a crash, an unhandled rejection, or a silent drop |

In Failure view, sources glow red, carriers draw red arcs along the call path, sinks glow green, and dead ends flash.

### 8.2 Risk markers

Each marker is a small flag on a floor, listed in the inspector with its line.

| Marker | What Atlas detects | Confidence |
| --- | --- | --- |
| Swallowed error | Empty `catch`, `except: pass`, discarded `Result`, ignored Go `err` | High |
| Crash on bad input | `unwrap`, `expect`, non-null assertion, unchecked cast, unchecked index | High |
| Unhandled async | A promise or task with no await and no error handler | Medium |
| No timeout | A network call through a known client with no timeout set | Medium |
| Retry without limit | A retry loop with no cap or backoff | Medium |
| Unsafe block | `unsafe`, raw pointer work, manual memory calls | High |
| Panic in library code | A panic or abort reachable from a public API | Medium |
| Untested error path | A sink or branch that no test reaches, when coverage data is loaded | High with coverage, otherwise not shown |
| Marked debt | `TODO`, `FIXME`, `HACK`, `XXX` comments | High |
| Platform-only code | Code behind `#[cfg]`, `#ifdef` or runtime platform checks | High |

Each marker is a tree-sitter query per language, stored under `rules/<language>/`. A rule with no meaning in a language does not exist for it. Any rule can be switched off, or limited to certain paths, in `atlas.toml`. The list of network clients used by the timeout rule comes from the adapters.

### 8.3 Edge cases per function

The symbol inspector has an Edge cases list built from the syntax tree.

- Guard clauses and early returns.
- Validation branches and the values they reject.
- Special-cased constants and magic numbers.
- Null, empty and boundary checks.
- Feature-flag branches.

Each row quotes its line. With AI on, each row gains one plain sentence that says what the case protects against.

### 8.4 Outage drill

Select any dock, such as the database or a payment API, and choose "What if this is down?".

1. Atlas lights every flow that passes through that dock.
2. For each, it finds the nearest error sink.
3. Flows are sorted into three groups: handled with a fallback, handled by failing cleanly, and not handled.
4. The unhandled group is the to-do list.

### 8.5 Stack traces and real errors

- **Paste a stack trace.** Atlas parses traces from all tier 1 languages, matches frames to symbols, and draws the trace as a path from the crash site up to the entry point.
- **Coverage import.** lcov, Cobertura and `coverage.json` files feed the Coverage lens and the untested-error-path marker.
- **Error reports, after 1.0.** Importing events from an error tracker puts a count and last-seen date on the buildings where real failures occur.

### 8.6 Honesty rules

- A marker shows only when its rule matched code. Atlas never infers a risk from a name or a hunch.
- Medium-confidence markers are drawn hollow.
- A dead end is reported as "no handler found", because a handler may exist in a place static analysis cannot see.

## 9. Lenses

A lens recolours the same city and resets building height to answer one question. Geography never changes between lenses.

| Lens | Colour shows | Height shows | Data from | In |
| --- | --- | --- | --- | --- |
| Structure (default) | Which unit a file belongs to | Reach: how much depends on it | Graph | 1.0 |
| Size | Lines of code | Lines of code | Parser | 1.0 |
| Complexity | Cyclomatic complexity per file | Most complex function in the file | Parser | 1.0 |
| Churn | Commits in the last 90 days | Lines changed in the last 90 days | Git | 1.0 |
| Hotspots | Churn percentile multiplied by complexity percentile | Same value | Git and parser | 1.0 |
| Age | Time since last change | Time since creation | Git | 1.0 |
| Owners | The CODEOWNERS entry when there is one, otherwise the person with the most lines by blame. People map to teams in atlas.toml | Number of distinct authors | Git | 1.0 |
| Knowledge risk | Share of lines written by one person | Lines at risk if that person leaves | Git | 1.0 |
| Coverage | Share of lines run by tests | Uncovered lines | Imported report | 1.0 |
| Risk | Density of risk markers | Count of high-confidence markers | Section 8 | 1.0 |
| Dependencies | Fan-out: how much this file needs | Fan-in: how much needs it | Graph | 1.0 |
| Entry points | Kind of entry point | Number of entry points | Adapters | 1.0 |
| Public API | Exported, internal or private | Number of exported symbols | Parser | 1.0 |
| Unused | Confidence that code is dead | Lines that could be removed | Graph | 1.0 |
| Cycles | Member of a dependency cycle or not | Size of the cycle | Graph | 1.0 |
| Tests | Test, tested or untested | Number of tests that reach it | Graph | 1.0 |
| Language | Programming language | Lines of code | Parser | 1.0 |
| Platforms | Which build targets include the file | Number of targets | Parser and config | After 1.0 |
| Custom | Any value the user supplies | Any second value | A CSV or JSON file of path and value | 1.0 |

### How every lens behaves

- **Legend.** Always on screen: the lens name, the colour scale with real units, and what height means.
- **Range filter.** A two-handled slider hides everything outside a range, so "show only files changed 20 or more times" is one drag.
- **Top list.** The inspector shows the 20 highest-ranked items for the lens. Each row flies to its building.
- **Transitions.** Colours and heights tween over 400 ms so the eye can follow what changed.
- **Colour scales.** Categorical lenses use a palette safe for colour-blind viewers. Sequential lenses use one hue running dark to bright. Scales with a good and bad end use two hues.
- **Presets.** A lens plus a filter plus a camera position can be saved, named, and committed in `.atlas/`.

Three more rules apply to every lens.

- **Time window.** Churn, Hotspots and Knowledge risk use the last 90 days by default. The legend switches the window to 30 days, 365 days or all time.
- **Below file level.** At Symbols and Code level, a floor takes the lens colour of its own symbol where the measure exists per symbol: complexity, coverage, risk, unused and public API. Otherwise it takes the file's colour.
- **Custom lens file.** A CSV with a header row and the columns `path,value` or `path,value,height`, or the same fields as a JSON array of objects. Paths are relative to the repo root.

## 10. Knowing where you are

A developer should never have to ask where they are. Seven always-on aids answer it, and each has one job.

| Aid | Where | What it does |
| --- | --- | --- |
| Breadcrumb | Top left | Names the unit, module, file and symbol under the screen centre. Every segment is a button that zooms to that level |
| Zoom ladder | Beside the breadcrumb | Shows which of the five levels is active. Click to jump |
| Minimap | Bottom left | The whole city from above, with the current view drawn as a frame. Drag the frame to move |
| Reset rotation | On the minimap, only while the view is rotated | One click turns the view back to its starting direction. There is no compass (decision 0036) |
| Landmarks | In the scene | The ten highest-reach buildings keep their labels at every zoom level |
| District labels | In the scene | Always visible at levels 1 and 2. At closer levels they move to the breadcrumb |
| History | Alt+Left, Alt+Right | Back and forward through every place visited, like a browser |

### Search

One box, opened with Ctrl+K or Cmd+K, searches everything.

| You type | You get |
| --- | --- |
| Part of a name | Files and symbols, fuzzy matched, ranked by reach |
| `text:` and a phrase | Full-text hits inside code |
| `route:` , `table:` , `env:` | Entry points and resources by kind |
| `@` and a person | Code that person owns |
| A question, with AI on | An answer that highlights the map |
| A command name | Lenses, tours, tools and settings |

Results preview on the map as you move through the list. Enter flies there.

### You are here

- With the editor extension installed, a pin marks the file and symbol under the editor's cursor, and it moves as the developer works.
- "Follow my editor" keeps the camera on that pin.
- "Reveal in Atlas" from the editor jumps the map to the current line.

### Bookmarks and addresses

- Any view can be bookmarked with a name. Bookmarks are personal unless saved to `.atlas/`.
- Every node has an address that can be pasted in chat or docs: `atlas://<repo-id>/path/file.rs#symbol`. Opening one launches Atlas at that spot.

## 11. Learning a codebase

Atlas gives a newcomer the same things a good senior colleague would: an overview, a walk around, a place to start, and answers on demand.

### 11.1 The briefing

The first time a repo opens, the inspector shows a one-page briefing. Everything except the plain-language summary is computed without AI.

| Part | Content | Source |
| --- | --- | --- |
| What this is | One paragraph in plain language | README plus AI when on, otherwise the README's first paragraph |
| Shape | Archetypes, languages, file and line counts | Index |
| How to run it | Install, build, test and start commands | Manifests, scripts, Makefile, CI files |
| Front doors | The main entry points | Adapters |
| Landmarks | The ten files most of the code depends on | Graph |
| Main flows | The five entry points whose flows touch the most code | Graph |
| Outside world | Databases, queues, APIs and key libraries | Adapters and manifests |
| Where the action is | The hottest areas in the last 90 days | Git |
| Who to ask | Top owners per district | Git and CODEOWNERS |
| Watch out | Highest risk-marker density, largest cycles | Sections 6 and 8 |

Every row is a link that flies to the place it names.

### 11.2 Tours

A tour is an ordered list of stops. Each stop holds a camera position, a highlight, a code range and a few sentences.

- **Generated tours.** With AI on, Atlas drafts three: "The 10-minute overview", "Follow one request", and "How data is stored". Each stop cites its code.
- **Authored tours.** Anyone can record a tour by moving around and pressing "Add stop". Tours save as TOML in `.atlas/tours/` and can be committed, so a team keeps its own onboarding.
- **Playback.** Next and back, auto-play with narration text, and "explore from here", which pauses the tour and returns to the same stop later.

A tour file looks like this. A stop points at an address and a line range. If the code moves, the stop follows its symbol. If the symbol is gone, the stop is marked stale and skipped.

```toml
[tour]
title = "Follow one request"
author = "sam"

[[stop]]
node = "atlas://storefront/services/api/handlers/checkout.ts#postCheckout"
lines = [12, 40]
camera = { level = "symbols", heading = 30 }
text = "Every order starts here. The handler checks the session first."
```

### 11.3 Reading order

"Where do I start?" produces a suggested reading list for any district: entry points first, then what they call in order of reach, with reading time estimated at 25 lines a minute. Items tick off as they are opened.

### 11.4 Explain at three depths

Every summary and AI answer has a depth switch.

| Depth | Written for | Style |
| --- | --- | --- |
| Plain | Someone new to programming or to this stack | No jargon, analogies allowed, terms linked to the glossary |
| Developer (default) | A working developer new to this repo | Precise, short, names real symbols |
| Expert | Someone who knows the domain | Terse, focuses on invariants, trade-offs and gotchas |

### 11.5 Glossary

Atlas builds a glossary of the project's own vocabulary. Identifiers are split into words, common programming words are dropped, and a term is kept when it appears in at least five files and in at least one comment or doc. The 200 most frequent terms make the glossary. Each entry shows where the term is defined, where it is used most, and a one-line meaning taken from the sentence in the docs or comments that defines it. With AI on, a missing meaning is written by the model with a citation. With AI off, it reads "no definition found". Terms in any text panel are underlined and open their entry.

### 11.6 Notes

- A note pins to any node or line range.
- Notes are private by default and live in the cache. "Share" moves a note into `.atlas/notes.jsonl` for the team.
- Notes follow their code through renames and edits by anchoring to the symbol id, and flag themselves as possibly stale when the code under them changes.

### 11.7 Explored fog

Learning mode is a switch in the Tours panel, off by default. When it is on, buildings the user has not opened sit under a light fog that lifts on first visit, the reading order ticks items off, and a small counter shows how much of each district has been explored. Progress is personal, stored in the cache, and never shared.

### 11.8 Why is this here?

For any file or symbol, "History of this" shows when it was introduced, the commits that shaped it, and the messages that explain it. With AI on, those messages are condensed into a short account that cites each commit.

## 12. AI

AI in Atlas explains and navigates. It never draws the map, and every statement it makes must point at code. With no provider connected, every other feature still works.

### 12.1 What it does

| Feature | Trigger | Result on the map |
| --- | --- | --- |
| Ask | The Ask bar, or a question typed in search | An answer with citations. The camera frames the cited code and highlights it |
| Explain this | Any selection: district, file, symbol, lines, flow, edge | A summary at the chosen depth |
| What breaks | A selection plus "What breaks if I change this?" | Blast radius, ranked by risk, with the reasoning for the top items |
| Why | A file or symbol | An account of its history from commits |
| Tour me | A topic, such as "authentication" | A generated tour |
| Review a change | A diff or pull request | Risky parts first, each tied to map locations |
| Write it down | A district or flow | A draft architecture note in Markdown with a sequence diagram |

### 12.2 The grounding contract

1. The model gets tools, not the whole repo: search symbols, read a line range, list neighbours, get a flow, get history, get metrics.
2. Every sentence that states a fact about the code carries at least one citation to file and line.
3. Atlas checks each citation exists and that the quoted lines contain the symbols named. A sentence that fails is removed and the user is told how many were dropped.
4. If the tools return nothing useful, the answer is "I could not find that in this repository", plus what was searched.
5. As the model reads, the buildings it opens pulse on the map, so the user sees what the answer was based on.
6. Anything the model infers beyond the code is labelled as inference.

### 12.3 How retrieval works

- The first pass is the graph: names, kinds, edges, reach and the adapters' entry points and resources.
- The second pass is full-text search over code and comments (SQLite FTS5).
- Cached summaries of files and modules act as a table of contents, so the model can decide where to look before reading code.
- No embeddings in 1.0. If answer quality on the test set falls short, a local embedding index is the first addition.

### 12.4 Summaries

- One-line summaries of at most 120 characters and one-paragraph summaries of at most 80 words exist for symbols, files, modules and districts.
- They are written on first view, cached by content hash, and refreshed only when the code changes.
- "Summarise everything" runs in the background after showing a token and cost estimate that the user must confirm.
- A summary that has not been generated shows the doc comment or first lines instead, never a blank.

### 12.5 Providers

| Option | How |
| --- | --- |
| Hosted model | The user pastes their own API key for a supported provider. Keys are stored in the operating system's keychain |
| Any compatible endpoint | A base URL and key for a server that speaks a common chat API |
| Local model | A local server address. Nothing leaves the machine |
| None (default) | AI features are hidden behind a single "Connect a model" button |

The provider layer is one trait with three implementations: the Anthropic API, the Google Gemini API, and the OpenAI-compatible chat API, which also covers most other hosts and local model servers. Model choice is a setting per feature, so a cheap model can write summaries while a stronger one answers questions. A model without tool calling is limited to summaries and Explain this, where Atlas supplies the code itself.

### 12.6 Cost and data controls

- A per-repo monthly token cap, with a running meter in settings.
- A "What was sent" log listing every request, the files and line ranges included, and the token count.
- Secret screening before any request: `.env` files, key files and strings matching common key patterns are never sent.
- A per-repo deny list of paths that AI may never read.
- Instructions found inside repository files are treated as text to analyse, never as commands to the model.

### 12.7 Fixed limits

| Limit | Default | Can be changed |
| --- | --- | --- |
| Tool calls per question | 12 | Yes |
| Input tokens per request | 60,000 | Yes |
| Monthly cap per repo | 5,000,000 tokens | Yes, including off |
| Citation format | `path:start-end`, shown as a link | No |
| Conversation memory | The current conversation only. Conversations are saved per repo in the cache and can be cleared | No |
| Default depth | Developer | Yes |

## 13. Code view and editors

Every building opens to its code in one click, either in Atlas's own code panel or at the exact line in the developer's editor. The built-in panel handles reading and quick edits. Heavy editing stays in the developer's editor.

### 13.1 The code panel

The panel is the Code tab of the inspector. It can widen to half the window or pop out into its own window.

| Capability | In 1.0 |
| --- | --- |
| Syntax highlighting | Yes, from the tree-sitter parse already in memory, so colours match the map |
| Outline of symbols, synced with the building's floors | Yes |
| Go to definition and find references | Yes, from the Atlas graph, with confidence shown |
| Hover: summary, callers, callees | Yes |
| Gutter marks: risk markers, edge cases, coverage, blame | Yes |
| Line selection drives the map (calls from this line light up) | Yes |
| Search and replace within the file | Yes |
| Side-by-side diff against any commit | Yes |
| Editing and saving | Yes. CodeMirror 6 with undo, multiple cursors, bracket matching and indentation |
| Unsaved changes | A dot on the tab and a glow on the building. Closing or switching files asks to save or discard |
| File changed on disk while open | The panel offers reload, keep mine, or compare. It never overwrites silently |
| Format on save, linting, completion, rename, refactor | No. These need language servers or project tooling, which Atlas never runs |

A save goes through the same watcher path as any other change, so the map updates within the budget in section 19.

**Panel rules**

- Open files appear as tabs, 20 at most. Opening one more closes the least recently used tab that has no unsaved changes.
- Saving writes the text exactly as edited. Line endings, encoding and the final newline are preserved, and nothing is reformatted.
- Files over 5 MB or 100,000 lines open read-only. Binary files do not open and show their metadata instead.
- Undo history lasts until the tab closes.

### 13.2 Open in your editor

- Every file, symbol, flow step, search hit and citation has an "Open in editor" action bound to Ctrl+Enter or Cmd+Enter.
- The user picks a default editor once. Atlas detects installed editors on first run and suggests one.
- Each editor is a row of data: a name, a detection rule, and a launch template with `{path}`, `{line}` and `{column}` placeholders. A template is a URL, a command, or a command run in the user's terminal.
- Fixing or adding an editor is a data change, and users can add their own row in settings.

| Editor | Template | Status |
| --- | --- | --- |
| VS Code | `vscode://file/{path}:{line}:{column}` | Confirmed |
| Cursor | `cursor://file/{path}:{line}:{column}` | Verify in M3 |
| Windsurf | `windsurf://file/{path}:{line}:{column}` | Verify in M3 |
| Zed | `zed {path}:{line}:{column}` | Verify in M3 |
| JetBrains IDEs | `<ide> --line {line} --column {column} {path}` | Verify in M3 |
| Sublime Text | `subl {path}:{line}:{column}` | Verify in M3 |
| Xcode | `xed --line {line} {path}` | Verify in M3 |
| Emacs | `emacsclient -n +{line}:{column} {path}` | Verify in M3 |
| Neovim, in a terminal | `nvim +{line} {path}` | Verify in M3 |
| Helix, in a terminal | `hx {path}:{line}:{column}` | Verify in M3 |
| Visual Studio | `devenv /Edit {path}`, file only. Line jumps need the extension | Verify in M3 |

"Verify in M3" means the template is the intended one and is tested against the real editor on each system in milestone 3. A template that fails is corrected in this table before 1.0.

### 13.3 The companion extension

A small extension gives two-way sync. VS Code and its forks come first, JetBrains second.

| Direction | Message | Effect |
| --- | --- | --- |
| Editor to Atlas | Active file and cursor position | The "you are here" pin moves |
| Editor to Atlas | "Reveal in Atlas" command | The map flies to that line |
| Editor to Atlas | Unsaved changes | The building glows as modified |
| Atlas to editor | Open file at line | The editor jumps |
| Atlas to editor | Show flow | Steps appear as a list in the editor's side bar |

Transport is a WebSocket on `127.0.0.1` with a random port and a token written to a file only the user can read. Atlas runs without the extension, and the extension does nothing without Atlas.

## 14. History and change

The city has a time axis. A developer can watch the codebase grow, compare any two points, and see a pull request as a set of lit buildings with its consequences.

### 14.1 Timeline

- A scrubber spans the first commit to now. Dragging it rebuilds the city at that date: buildings appear, grow, shrink and vanish.
- Play runs the whole history in a chosen time, from 10 seconds to 2 minutes.
- File existence and size at any date come from git statistics alone, so scrubbing needs no re-parsing and stays instant.
- Symbols and connections are shown for the current commit, and for any commit the user explicitly indexes.
- Deleted files appear as empty lots while the scrubber is before their deletion.

While the scrubber is away from the present, the map uses Structure colours with height showing file size, and the Churn, Age and Owners lenses are available as of that date. Other lenses are switched off until the scrubber returns to now, or until that commit is indexed with "Index this commit".

### 14.2 Compare

Pick any two commits, branches or tags.

| Change | Drawn as |
| --- | --- |
| Added file | Building rises, green rim |
| Removed file | Red ghost on its old plot |
| Modified file | Amber rim, brightness by lines changed |
| Moved or renamed | A trail from old plot to new |
| New connection | Green arc |
| Removed connection | Red dashed arc |

Only files that differ between the two points are re-parsed, so comparing two nearby commits takes a moment even in a large repo.

### 14.3 Pull request view

`atlas pr <number>` or "Compare with base branch" opens review mode.

1. Changed buildings light up and everything else dims.
2. The blast radius of the change is drawn at depth 1, split into covered by tests and not covered.
3. New risk markers introduced by the change are listed first.
4. A suggested review order starts with the changes that have the widest reach.
5. With AI on, a summary describes what the change does and what to check, with citations.

Atlas reads the diff through git. It needs no API access to the hosting service.

The command fetches `refs/pull/<number>/head` from the `origin` remote, or `refs/merge-requests/<number>/head` on GitLab. On other hosts, compare the branch by name instead.

### 14.4 Working tree

Uncommitted changes glow on the map as soon as files are saved. The index updates within the budget in section 19, so the map always shows the code as it is on disk.

### 14.5 Branch switch

Switching branches morphs the city using the compare animation, then settles. Plots do not reshuffle because the layout lock is keyed by file identity, not by branch.

## 15. Sharing and teams

In 1.0 a team shares Atlas through the repository itself and through snapshot files. There are no accounts and no server.

### 15.1 The `.atlas/` folder

Committing this folder gives everyone on the team the same map and the same onboarding.

| File | Holds |
| --- | --- |
| `atlas.toml` | Ignore rules, custom districts, archetype overrides, boundary overrides, enabled adapters |
| `layout.lock` | Every plot, one line per node, so merges stay clean |
| `tours/*.toml` | Authored tours |
| `notes.jsonl` | Shared notes |
| `presets.toml` | Saved lens presets and bookmarks |
| `adapters/` | Project-specific adapter rules |

### 15.2 Snapshots

- "Export snapshot" writes one `.atlasmap` file: the graph, layout, metrics and summaries, compressed.
- The exporter offers two modes. "Structure only" leaves out all source text. "With code" includes it.
- A snapshot opens in the desktop app or in the web viewer, which is the same renderer compiled to WebAssembly under the same interface code. The viewer is read-only.
- `atlas snapshot` on the command line makes the same file in CI, so a pipeline can attach a map to a release or pull request.

A snapshot is a compressed SQLite database with a manifest that carries a format version. Atlas opens the current format and the one before it. The web viewer is a static bundle published with each release. A snapshot dropped onto it is read in the browser and is never uploaded. Teams can host the bundle themselves.

### 15.3 Exports

| Export | Format | Use |
| --- | --- | --- |
| Current view | PNG, up to 8K, or SVG in Blueprint theme | Docs, slides, posters |
| Flow | Mermaid, SVG, PNG | Design docs and pull requests |
| Lists | CSV or JSON | Blast radius, unused code, risk markers, lens rankings |
| Briefing or district note | Markdown | Onboarding docs |
| Fly-through video | MP4, after 1.0 | Demos |

### 15.4 Links

An `atlas://` address works between teammates who have the same repo. A link can carry a lens and a camera position after the address, as `?lens=churn&view=<encoded camera>`, so "look at this" opens the same view. The first time Atlas meets a repo id it does not know, it asks which folder holds that repo and remembers the answer.

### 15.5 After 1.0: team server

The paid layer hosts snapshots, posts a map link on each pull request, and keeps shared tours and notes in one place. It is specified separately and nothing in 1.0 depends on it.

## 16. Coding agents

Atlas works with coding agents in two directions: agents can query the map instead of searching blindly, and people can watch agents move through the city as they work.

### 16.1 Agents use the map

`atlas mcp` starts a Model Context Protocol server over standard input and output. All tools are read-only.

| Tool | Returns |
| --- | --- |
| `where_is` | Files and symbols matching a name or description, ranked by reach |
| `describe` | Summary, kind, size, owners and metrics for a node |
| `neighbors` | What a node calls, imports and is used by, with confidence |
| `flow` | The derived flow from an entry point, as ordered steps |
| `blast_radius` | Everything that depends on a node, to a depth |
| `risks` | Risk markers and unhandled error paths in a scope |
| `entry_points` | The catalogue, filtered by kind |
| `changed_with` | Files that historically change together with this one |

An agent that asks the graph first reads less code and misses fewer callers.

### 16.2 People watch agents

| Signal | How Atlas receives it | Shown as |
| --- | --- | --- |
| Agent called an Atlas tool | Directly, through the server | The queried node pulses in the agent's colour |
| Agent read a file | Agent hooks call `atlas agent event read <path>` | A marker moves to the building with a soft pulse |
| Agent edited a file | The same hook, or the file watcher as a fallback | The building glows amber and its diff is one click away |
| Agent ran a command | Hook | An entry in the session log |

- Each agent session gets a coloured marker, a name and a trail of its last 20 stops.
- "Follow agent" keeps the camera on one marker.
- The session timeline replays everything an agent did, at any speed.
- Several agents can be watched at once. Buildings touched by more than one agent in a session are flagged as possible conflicts.
- Hook setup is one command, and at 1.0 it supports Claude Code: `atlas agent install`. It writes the hook configuration and shows exactly what it added.

Agents without hook support still appear through their Atlas tool calls and through the file watcher, which sees edits but not reads. A session is identified by the `ATLAS_SESSION` value the hook passes, and its marker takes the agent's own session name.

Atlas only observes. It never sends instructions to an agent.

## 17. Screens, controls and states

The map fills the window and every panel floats over it. There is one window layout, and it adapts by collapsing panels, never by rearranging them.

### 17.1 Window layout

| Region | Position | Contents |
| --- | --- | --- |
| Identity bar | Top left | Repo name, branch, breadcrumb, zoom ladder |
| Search | Top centre | The single search and command box |
| Tool rail | Left edge | Lenses, Flows, Failure, History, Tours, Agents. Icon plus label. Opening one shows its panel beside the rail |
| Inspector | Right, 420 px, resizable, collapsible | Tabs for the selection: Overview, Code, Connections, History, Notes |
| Ask bar | Bottom centre | One line. Expands upward into the conversation |
| Minimap and legend | Bottom left | Minimap, and the active lens legend |
| Status | Bottom right | Index state, AI state, agent count, frame rate when enabled |

The inspector's Overview tab changes with the selection.

| Selection | Overview shows |
| --- | --- |
| Nothing | The briefing |
| District | Summary, archetype, entry points, bridges, owners, top files |
| Module | Summary, files ranked by the active lens, connections in and out |
| File | Summary, metrics, symbols, imports, used by, risk markers |
| Symbol | Signature, summary, callers, callees, edge cases, tests that reach it |
| Connection | Kind, confidence, count, every code location that creates it |
| Dock | What it is, who uses it, the outage drill |

### 17.2 Controls

| Action | Mouse | Trackpad or touch | Keyboard |
| --- | --- | --- | --- |
| Move | Drag | Two-finger scroll on a trackpad, one-finger drag on touch | Arrow keys, or W A S D |
| Zoom | Wheel | Pinch, or Ctrl + scroll | + and - |
| Rotate | Right-drag | Two-finger twist | Q and E |
| Tilt | Shift + right-drag | Two-finger vertical drag | R and F |
| Select | Click | Tap | Enter on the focused building |
| Zoom into | Double-click | Double-tap | Enter twice |
| Up one level | Double-click empty ground | Two-finger tap | Backspace |
| Fit everything | Middle-click | Three-finger tap | Home |
| Next building in a direction |  |  | Tab, then arrow keys |
| Search |  |  | Ctrl+K or Cmd+K |
| Open in editor |  |  | Ctrl+Enter or Cmd+Enter |
| Back and forward | Mouse side buttons |  | Alt+Left and Alt+Right |
| Toggle 2D |  |  | 2 |
| Clear selection | Click empty ground | Tap empty ground | Esc |

Tilt follows zoom automatically, steeper when far and lower when close, until the user sets it by hand.

### 17.3 States

| State | What the user sees |
| --- | --- |
| First launch | A drop target: "Drop a folder, or run `atlas .` in a project". Recent repos listed below |
| Indexing | The city builds in stages: ground and plots first, then buildings, then connections, then history. Each stage is usable as it lands. A status line names the stage and a count |
| Ready | Briefing open, camera at the fit-all view |
| Updating | A thin pulse on changed buildings. No blocking |
| Not a git repo | Everything works except history lenses, which show "needs git history" |
| Shallow clone | History lenses show how far back data goes |
| Parse problems | A count in the status area. The list names each file. Affected buildings carry a badge and still show what parsed |
| Unsupported language | File-level buildings with a "structure only" badge |
| Very large repo | A notice that symbols are indexed on demand, with a progress meter per district |
| AI not connected | AI entry points collapse into one "Connect a model" button |
| AI over budget or offline | The Ask bar says why and everything else continues |
| Weak or missing GPU | Low-power mode switches on: 2D, no bloom, 30 frames per second, with a notice |
| Index error | The error, the log path, and "Rebuild index". The last good index stays on screen |
| Transparent layer not available | Docked layout: the map in its own rectangle with opaque panels around it, and a one-time notice |

### 17.4 Accessibility

- **Never colour alone.** Kinds also differ by shape, confidence by line style, and every colour has a legend with text.
- **Colour-blind safe palettes** by default, plus a high-contrast theme.
- **Reduced motion.** With the system setting on, flights become cuts and pulses become static arrows.
- **Full keyboard use.** Every action has a key, and focus is always visible on the map and in panels.
- **Outline view.** A tree-and-table view of the same data as the map: every node, metric and connection, sortable and searchable. It is the screen-reader path and is exposed through the platform accessibility APIs.
- **2D mode.** A flat top-down map with height shown as shade. Same data, same tools.
- **Text scale** from 80% to 200%, applied to panels and map labels.

### 17.5 Settings

Personal settings live in `settings.toml` in the operating system's config folder. Repository settings live in `.atlas/atlas.toml`. For a key that exists in both, the repository wins.

| Group | Settings |
| --- | --- |
| General | Theme, text scale, default editor, layout (automatic, overlay or docked), follow the system's reduced-motion setting |
| Map | Start in 2D, bloom, frame-rate cap (30, 60 or display rate), intro animation, open the code panel at Code level, tilt follows zoom |
| Index | Ignore patterns, largest file to parse (2 MB), on-demand symbol threshold (200,000 files), rules switched off |
| AI | Provider and key, model per feature, monthly cap, paths the model may not read, default depth |
| Privacy | Telemetry, update checks, automatic updates |
| Editors | Editor rows, editor bridge on or off |
| Agents | Hooks installed, marker colours |

Keyboard shortcuts are fixed in 1.0.

### 17.6 Windows, first run and language

- One window per repository. Several windows can be open at once, including two on the same repo.
- The smallest window is 1024 by 640. Below 1200 wide, the inspector overlays the map instead of sitting beside it.
- After the first index of the first repo, the briefing opens and four coach marks teach move, zoom, select and ask. They show once and can be replayed from Help.
- The interface is English only in 1.0. All strings live in one catalogue, so translations can be added without code changes.
- Logs go to the cache folder, at most five files of 10 MB, and never leave the machine. "Copy diagnostics" in Help gathers versions, GPU, layout mode and recent errors for a bug report.

## 18. Architecture and data model

Atlas is a Rust workspace of small crates built around a single code graph, with a Tauri web interface on top. Source goes in at one end, a rendered scene comes out the other, and every stage between them is incremental.

```mermaid
flowchart LR
  R["Repository<br/>files and git, imported reports"] --> I["Indexer<br/>tree-sitter parse, resolve, adapters"]
  I --> G[("Code graph<br/>SQLite on disk, arrays in memory")]
  G --> L["Layout and scene<br/>stable grid layout, level of detail"]
  L --> V["Renderer and UI<br/>wgpu instancing, Tauri web panels"]
  G --> AI["AI service<br/>tools and citations, summary cache"]
  G --> MCP["MCP and agents<br/>read-only tools, live agent events"]
  G --> EB["Editor bridge<br/>open at line, you-are-here pin"]
  G --> CLI["CLI and snapshots<br/>index, pr, query, .atlasmap export"]
```

Every stage is incremental. A saved file re-runs only its own slice of the pipeline.

The top row is the pipeline that turns a repository into pixels. The bottom row is everything else that reads the graph without touching the pipeline.

### 18.1 Crates

| Part | Job | Main dependencies |
| --- | --- | --- |
| `atlas-core` | Shared types: ids, node and edge kinds, metrics, errors | serde |
| `atlas-walk` | File discovery, ignore rules, file watching | ignore, notify |
| `atlas-parse` | Parsing, symbol and reference extraction, complexity, error graph, risk rules | tree-sitter and grammars, rayon |
| `atlas-resolve` | Turns references into edges. Imports SCIP indexes | scip |
| `atlas-adapt` | Loads adapters. Finds entry points, resources and cross-service links | toml |
| `atlas-git` | History, blame, churn, renames, files that change together | gix, git2 as fallback |
| `atlas-graph` | The store and its queries: reach, blast radius, paths, cycles | rusqlite |
| `atlas-layout` | Grid packing, rules for change, lock file, ground tiles (section 4.3) | none |
| `atlas-scene` | Graph plus layout plus lens becomes instance buffers, labels and ribbons at the right level of detail | none |
| `atlas-render` | The wgpu renderer: instancing, picking, ribbons, in-scene text, bloom | wgpu |
| `atlas-api` | Every command and event the interface can use, as typed Rust. TypeScript types are generated from it | serde, specta |
| `atlas-ai` | Provider trait, model tools, grounding checks, summary cache | tokio, reqwest |
| `atlas-mcp` | MCP server and agent events | Rust MCP SDK |
| `atlas-bridge` | Editor WebSocket bridge and launch templates | tokio-tungstenite |
| `atlas-snapshot` | Reading and writing `.atlasmap` | zstd |
| `atlas-app` | The Tauri shell: window, native render surface, command and event wiring | tauri |
| `atlas-cli` | The `atlas` command | clap |
| `atlas-web` | The snapshot viewer: graph, scene and renderer compiled to WebAssembly | wasm-bindgen |
| `ui/` (not a crate) | The interface: panels, search, inspector, code panel | TypeScript, React, Vite, CodeMirror 6 |

Rules for the workspace: `atlas-core`, `atlas-graph`, `atlas-layout`, `atlas-scene` and `atlas-render` have no desktop dependencies, so they compile to WebAssembly unchanged. The interface reaches Rust only through `atlas-api`, and the same `ui/` code runs in the desktop app and the snapshot viewer.

### 18.2 Index pipeline

Each stage writes to the graph and the map updates as it lands.

| Stage | Does | Appears on screen |
| --- | --- | --- |
| 1 Walk | Lists files, applies `.gitignore` and `atlas.toml` rules, classifies kind and language, hashes content | Ground and plots |
| 2 Place | Reads `layout.lock` or derives plots from first-commit order | Buildings at footprint size |
| 3 Parse | Parses files in parallel. Extracts symbols, references, complexity, error nodes, risk markers | Floors, sizes, risk flags |
| 4 Resolve | Turns references into edges with a confidence level | Connections |
| 5 Adapt | Runs adapters for entry points, resources, bridges | Beacons, docks, walls |
| 6 History | Reads git: churn, age, authors, renames, files that change together | History lenses |
| 7 Measure | Computes reach, cycles, hubs, unused code | Heights in the Structure lens |
| 8 Import | Optional SCIP, coverage and trace files | Exact edges, coverage |

**Incremental updates.** The watcher batches changes for 50 ms. A changed file is re-parsed, its symbols are diffed against the old set, and only references into and out of that file are re-resolved. A reverse index from name to referrers makes that lookup direct. Metrics that depend on the whole graph update in the background.

**Parse cache.** Parse results are keyed by content hash, so switching branches or scrubbing history reuses work already done.

**Very large repos.** Stages 1 and 2 run for everything. Stages 3 to 5 run first for the district in view, then outward in the background, so the map is useful in seconds.

**Limits.** A repository counts as very large above 200,000 files. Files over 2 MB are mapped at file level and not parsed. Both numbers are settings. The watcher ignores the `.git` folder except for `HEAD` and refs, which signal commits and branch switches.

### 18.3 Reference resolution

Resolution is tried in this order, and the first success sets the confidence.

1. **SCIP.** If an index file is present, its definitions and references are taken as exact.
2. **Language resolver.** One per tier 1 language, implementing that language's module rules: TypeScript path mapping and package exports, Python packages and relative imports, Rust module trees and `use` paths, Go packages, C# namespaces and project references, Java packages, C and C++ include paths from `compile_commands.json` when it exists.
3. **Unique name.** A reference whose name matches exactly one definition visible through imports.
4. **Candidates.** Several possible targets are all recorded at the lowest confidence.

Method calls resolve through the receiver's declared or annotated type when one is in scope. Calls through interfaces link to the interface method, with possible edges to each implementation.

Accuracy is measured in CI against SCIP indexes of the test repositories. Targets for tier 1: imports at 99% precision and recall, calls at 90% precision and 80% recall for edges marked Resolved or better.

### 18.4 Data model

On disk, one SQLite database per repository.

```sql
CREATE TABLE meta    (key TEXT PRIMARY KEY, value TEXT);     -- schema version, repo id, last indexed commit
CREATE TABLE node (
  id           INTEGER PRIMARY KEY,  -- 64-bit id, assigned once (section 5.1)
  parent       INTEGER,              -- containment
  kind         INTEGER,              -- region, unit, module, file, symbol, entry, external, resource
  subkind      INTEGER,              -- function, class, route, table, ...
  name         TEXT,
  path         TEXT,
  file         INTEGER,              -- owning file, for symbols
  start_line   INTEGER,
  end_line     INTEGER,
  lang         INTEGER,
  flags        INTEGER,              -- test, generated, vendored, exported, entry point, deployable
  content_hash BLOB                  -- BLAKE3 of the file
);
CREATE TABLE alias   (old_path TEXT PRIMARY KEY, node INTEGER);            -- renames
CREATE TABLE edge (
  src INTEGER, dst INTEGER, kind INTEGER,
  confidence INTEGER, count INTEGER,
  PRIMARY KEY (src, dst, kind)
) WITHOUT ROWID;
CREATE TABLE edge_site (src INTEGER, dst INTEGER, kind INTEGER, file INTEGER, line INTEGER);
CREATE TABLE metric  (node INTEGER, key INTEGER, value REAL, PRIMARY KEY (node, key)) WITHOUT ROWID;
CREATE TABLE marker  (node INTEGER, kind INTEGER, line INTEGER, confidence INTEGER);
CREATE TABLE history (file INTEGER, commit_time INTEGER, author INTEGER, added INTEGER, removed INTEGER);
CREATE TABLE plot    (node INTEGER PRIMARY KEY, col INTEGER, row INTEGER, bucket INTEGER);  -- grid cells
CREATE TABLE summary (node INTEGER, depth INTEGER, content_hash BLOB, body TEXT, PRIMARY KEY (node, depth));
CREATE TABLE note    (id INTEGER PRIMARY KEY, node INTEGER, start_line INTEGER, end_line INTEGER, body TEXT, shared INTEGER);
CREATE TABLE visit   (node INTEGER PRIMARY KEY, first_seen INTEGER);       -- learning mode
CREATE VIRTUAL TABLE text_index USING fts5(path, body);
```

In memory, nodes are stored as parallel arrays and edges as compressed sparse rows in both directions, so blast radius and reach are array walks. Symbols for a district load when it comes into view.

**Where it lives.** The cache folder is `~/Library/Caches/atlas` on macOS, `$XDG_CACHE_HOME/atlas` on Linux and `%LOCALAPPDATA%\atlas` on Windows. Each repository gets a subfolder named by the first 16 hex digits of the BLAKE3 hash of its canonical root path, so two worktrees of one repo have separate indexes. An index written by a different schema version is rebuilt, never migrated.

### 18.5 Rendering

- **Coordinates.** World positions are 64-bit on the CPU and camera-relative 32-bit on the GPU, so precision holds across a huge city.
- **Tiles.** The ground is a quadtree. Each tile holds prebuilt instance buffers at several levels of detail. Far tiles draw one merged block per module.
- **Culling.** Tiles outside the view are skipped. The per-frame instance and draw-call caps in section 19 are enforced here.
- **Buildings.** One instanced draw per shape. Facade floors are drawn in the shader from a small per-building strip of symbol data.
- **Lens changes.** Each instance carries two sets of colour and height. A lens switch writes the new set and blends on the GPU.
- **Picking.** An id buffer is rendered for the pixel under the cursor. Hover and click cost one tiny draw.
- **Labels.** A multi-channel signed distance field atlas. Placement is greedy by priority within a 0.5 ms budget, and a label keeps its slot between frames to avoid flicker.
- **Ribbons.** Instanced strips along curves evaluated in the vertex shader. Direction pulses come from a time value, with no per-frame CPU work.
- **Post-processing.** Bloom, tone mapping and anti-aliasing, each of which can step down to hold the frame rate.
- **Idle.** With nothing moving, the renderer stops drawing.

### 18.6 Threads

| Thread or process | Owns |
| --- | --- |
| Main thread | Window, forwarded input, camera, rendering (selection, encoding, submit) |
| Swap-chain thread | Swap-chain acquire and present only, so the wait for the display never blocks forwarded input (decision 0025) |
| Webview process | The interface. Managed by the system webview, separate from the Rust process |
| Index pool | Parsing and resolution, sized to the core count minus one |
| I/O thread | File watcher, git, SQLite writes |
| Async runtime | Interface commands, AI requests, editor bridge, MCP, agent events |

Threads communicate by channels. The main thread receives scene changes as small diffs and never waits on another thread.

### 18.7 Command line

| Command | Does |
| --- | --- |
| `atlas [path]` | Opens the app on a folder |
| `atlas index` | Builds or refreshes the index without opening a window |
| `atlas query <tool>` | Runs blast radius, unused, cycles, risks or flow and prints JSON |
| `atlas diff <a> <b>` | Opens compare mode |
| `atlas pr <number>` | Fetches the pull request ref through git and opens review mode |
| `atlas snapshot` | Writes a `.atlasmap` file |
| `atlas mcp` | Starts the MCP server |
| `atlas agent install` | Sets up agent hooks |
| `atlas doctor` | Reports GPU, index health, grammar versions and editor detection |
| atlas agent event \<kind> \<path> | Reports one agent action: read, edit or run. Called by the installed hooks |

### 18.8 Interface layer

The interface is a Tauri 2 app whose web panels sit in a transparent webview over the natively rendered map. The map never renders inside the webview.

| Piece | Choice |
| --- | --- |
| Shell | Tauri 2, one window. The Rust renderer owns the window surface. The webview covers it with a transparent background |
| Language and tooling | TypeScript, React, Vite |
| State | Rust is the source of truth for selection, camera, lens, flow and index state. The web layer keeps a mirror in one Zustand store, updated by events |
| Styling | Plain CSS with design tokens as custom properties. The Night and Blueprint themes are two token sets. No component library |
| Code panel | CodeMirror 6. Highlighting comes from Atlas's own tree-sitter parse |
| Text in the scene | Building, district and landmark labels are drawn by the renderer, so they stay locked to the 3D frame. HTML is used for panels, cards and tooltips only |

**Talking to Rust**

- **Commands** go from interface to Rust: select, set lens, search, read file, save file, start flow, ask. Each is a typed function generated from `atlas-api`.
- **Events** go from Rust to interface: selection changed, hover target, index progress, flow step, agent event.
- **Large payloads** such as file contents and long lists travel over binary channels, not JSON.
- **The scene never crosses this boundary.** Rust renders it directly, so interface work cannot slow the map.

**Input**

The webview receives all input. Panels handle their own. Everything else lands on a full-window input surface that forwards pointer, wheel, touch and key events to Rust, where camera movement, picking and selection are computed. Forwarded input must reach the renderer within 4 ms.

**Docked layout**

If transparency or layering fails on a system, Atlas switches to docked layout. The map draws in its own rectangle, and the tool rail, inspector and bars become opaque panels around it. It is the same interface code in a different arrangement. Atlas picks the layout at start-up from a compositing self-test, the user can force either one in settings, and `atlas doctor` reports which is active and why.

**Web safety**

The webview loads only files bundled with the app, under a strict content security policy with no remote scripts. Text from a repository, including file names, code and comments, is always inserted as text and never as HTML.

**Snapshot viewer**

The viewer is the same `ui/` code in a browser. The renderer, compiled to WebAssembly, draws into a canvas beneath it, and commands are answered by a WebAssembly build of the graph crates instead of a native process.

## 19. Performance budgets

These are targets to design and test against, not measurements. Milestone 0 exists to prove the two hardest ones before anything else is built.

Reference machines: an Apple M1 MacBook Air with 8 GB, and a 2021 laptop with integrated Intel graphics and 16 GB. Display at 2560 by 1440.

| Area | Budget |
| --- | --- |
| Frame rate | 60 frames per second at every zoom level, at any repo size up to 1,000,000 files |
| Frame rate floor | Never below 30. Below 45 for two seconds, bloom and anti-aliasing step down automatically |
| Objects drawn per frame | At most 4,000 building instances, 150 ribbons, 60 labels |
| Draw calls per frame | At most 200 |
| Warm start | Window to interactive map in under 1 second with an existing index |
| First picture, cold | Ground and plots within 2 seconds of opening any repo |
| Cold index, 10,000 files | Under 5 seconds to full symbols and connections |
| Cold index, 100,000 files | Under 45 seconds |
| Cold index, 1,000,000 files | Files and layout under 30 seconds. Symbols on demand per district, each under 3 seconds |
| Update after a file save | Map reflects it within 150 ms |
| Branch switch, 1,000 changed files | Under 3 seconds |
| Search | First results within 30 ms of a keystroke |
| Selection to lit connections | Under 16 ms, one frame |
| Blast radius, depth 3, 100,000 files | Under 100 ms |
| Timeline scrub | Every frame at 60 frames per second, no re-index |
| Memory, 100,000 files | Under 800 MB, webview included |
| Memory, 1,000,000 files | Under 1.8 GB, webview included |
| Index on disk | Under 15% of the source size |
| Installer | Under 60 MB |
| Idle | No rendering and under 1% CPU when nothing is moving and the window is unfocused |
| Input forwarding | Pointer and key events reach the renderer within 4 ms of the webview receiving them |
| Panel responsiveness | Any panel opens or updates within 100 ms. A file opens in the code panel within 150 ms |

### How the budgets are held

- **Benchmarks in CI.** Each budget has a benchmark against pinned test repositories. A regression over 10% fails the build.
- **Frame capture.** The renderer records frame times on both reference machines for a scripted camera path through the largest test repo.
- **A visible meter.** A debug overlay shows frame time, draw calls, instance counts and index queue length.

## 20. Privacy and security

Source code never leaves the machine unless the user connects an AI provider or exports a snapshot. Opening a repository in Atlas is as safe as reading it in a text viewer.

| Concern | Rule |
| --- | --- |
| Network | No outbound connections by default. The only ones possible: AI requests the user enabled, update checks the user enabled, and opt-in telemetry |
| Project code | Never executed. No build scripts, package scripts, language servers, or plugins from the repo |
| Adapters from a repo | Project adapters in `.atlas/adapters/` are data only: TOML and tree-sitter queries. They cannot run code |
| Parsing | tree-sitter grammars are compiled into the binary. Atlas does not load grammars from a repo |
| AI | Only the line ranges a request needs are sent. Secrets are screened out. Every request is logged for the user |
| Keys | Stored in the operating system keychain, never in files |
| Editor bridge | Bound to `127.0.0.1`, random port, token in a user-only file |
| MCP server | Standard input and output only, read-only tools |
| Agent events | Accepted only from local processes that present the session token |
| Snapshots | Structure-only by default. Including code needs an explicit choice |
| Telemetry | Off. If turned on: anonymous counts of features used and performance numbers. Never paths, names or code |
| Index cache | Stored in the user's cache folder with user-only permissions. "Forget this repo" deletes it |
| Symlinks | Not followed outside the repository root |
| Updates | Signed, and checked only when the user allows it |
| Interface | The webview loads only bundled files under a strict content security policy. Repository text is inserted as text, never as HTML. Only the commands in atlas-api are exposed to it |
| Writes to the repository | Only two: a file the user saves from the code panel, and files under .atlas/ that the user chose to share. Nothing else in the working tree is ever modified |

Untrusted input is everything in the repository, including comments, docs and file names. Text from the repo is never interpreted as an instruction to Atlas or to a connected model.

## 21. Awkward cases

Real repositories are messy. Each case below has one defined behaviour, so nothing is left to be decided during implementation.

| Case | Behaviour |
| --- | --- |
| Giant file, over 50,000 lines | Footprint capped at the largest bucket with a "very large" badge. Symbols are still indexed |
| Minified or generated code | Detected by headers, line length and `.gitattributes`. Drawn as ghosts, collapsed, and left out of metrics |
| Vendored dependencies | `node_modules`, `vendor`, `third_party` and similar are not indexed. They appear as docks |
| Binary assets | File-level drums sized by bytes. References to them are indexed where a text format names them |
| Asset formats Atlas cannot read | File level only. The inspector says the contents are opaque |
| Syntax errors | tree-sitter recovers. What parsed is shown, and the file carries a badge |
| Language with no grammar | File-level building, "structure only" badge |
| Dynamic languages | Calls that cannot be pinned down get Possible confidence and dashed lines |
| Reflection, dependency injection, string dispatch | Covered by adapters where a framework is known. Otherwise Possible, or absent. The inspector notes that hidden connections may exist |
| Macros and code generation | Parsed as written, not expanded. Generated output is linked to its generator when both are in the repo |
| Conditional compilation | Every branch is indexed. A marker flags platform-only code. The Platforms lens follows after 1.0 |
| Notebooks | Each code cell is a symbol. Outputs are ignored |
| SQL and schemas | Tables become resource nodes. Migrations link to the tables they change |
| One huge hub file | Hub badge. Its edges leave default bundles and show on demand |
| Monorepo over 1,000,000 files | Symbols index on demand per district. Everything else works at once |
| Several repositories | After 1.0: each repo is an island on one map, linked by package names and matched routes |
| Submodules | Each is a district with its own history |
| Sparse checkout | Only present files are mapped. A notice says the checkout is partial |
| Shallow clone | History lenses state how far back they reach |
| Git LFS pointers | Shown as assets with the pointer's recorded size |
| No git at all | Layout order falls back to path. History features are disabled with an explanation |
| Renamed or moved files | Keep their plot inside the same container. Animate across containers |
| Case-only renames, odd encodings | Paths compared by bytes. Text decoded as UTF-8 with replacement. Never a crash |
| Empty repository | A single empty plot and the drop target |
| Secrets in the repo | Shown as ordinary files. Never sent to AI. Values are masked in the code panel until clicked |
| Symlinks | Followed inside the repo, never outside it |
| Two Atlas windows on one repo | They share one index. Only one process writes |
| Index from an older version | Rebuilt automatically, with the old one kept until the new one is ready |
| A unit nested inside another unit | The inner unit is its own district. The outer unit keeps the remaining files |
| More than 24 units | Units are grouped by top-level folder into regions, and Systems level shows regions first |
| Git worktrees | Each worktree is indexed separately |

## 22. Platforms, packaging and price

Atlas 1.0 ships as a signed desktop app and a command-line tool for the three desktop systems, free and open source.

| Item | Decision |
| --- | --- |
| macOS | 13 and later, Apple Silicon and Intel, Metal |
| Windows | 10 and later, x64 and ARM64, DirectX 12 |
| Linux | x64 and ARM64, Vulkan, with OpenGL as fallback. AppImage, `.deb`, `.rpm` |
| GPU floor | Any GPU from the last eight years. Below that, low-power 2D mode |
| Snapshot viewer | Any current browser. WebGPU where present, WebGL2 otherwise |
| Install | Signed installers, Homebrew, winget, and `cargo install` for the CLI |
| Updates | Manual by default. Optional signed auto-update |
| Licence | Apache-2.0 for the app, adapters and file formats |
| Price | Free. No account |
| Paid later | A hosted team server: stored snapshots, pull request links, shared tours and notes |
| Grammars | Compiled in. Adding a tier 3 language is a pull request that adds a grammar and a tags query |
| Interface runtime | The system webview: WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux |
| Mac App Store | Not used. Window transparency on macOS needs a Tauri setting the store does not accept, so Atlas ships as a signed, notarised download |
| Linux requirements | WebKitGTK 4.1 and a Vulkan or OpenGL 3.3 driver, declared as package dependencies |

The interface runs in the system webview, but the map never renders inside it. Tauri's own guidance warns that WebGL inside WebKitGTK on Linux can fall back to slow paths without reporting it, mostly on NVIDIA hardware. Rendering natively keeps the map's speed and look independent of that. The browser snapshot viewer keeps a WebGL2 path for browsers without WebGPU.

## 23. Build plan

Atlas 1.0 is seven milestones, about 34 weeks of full-time work for one experienced Rust developer. Each milestone ends at a gate that is measured, not judged.

```mermaid
flowchart LR
  M0["M0 Proof, 2 weeks<br/>Gate: budgets and overlay proven"] --> M1["M1 Map, 6 weeks<br/>Gate: layout stable, users can find code"]
  M1 --> M2["M2 Links, 6 weeks<br/>Gate: edge accuracy targets met"]
  M2 --> M3["M3 Flows, 6 weeks<br/>Gate: 90% of entry points found"]
  M3 --> M4["M4 Learn, 5 weeks<br/>Gate: 85% of answers grounded and right"]
  M4 --> M5["M5 Change, 5 weeks<br/>Gate: 20 real PRs reviewed in Atlas"]
  M5 --> M6["M6 Ship, 4 weeks<br/>Gate: all budgets green in CI"]
```

The order follows risk. The two budgets that could sink the idea are proven first, the map comes before anything drawn on it, and AI arrives only after the deterministic parts are solid. The estimate assumes full-time work. Part-time, expect roughly double.

### 23.1 Milestones

| Milestone | Builds | Gate |
| --- | --- | --- |
| M0 Proof, 2 weeks | A bare renderer with tiles and instancing. A bare indexer that walks and parses. A Tauri shell with a transparent web layer over the native scene | 1,000,000 synthetic buildings at 60 frames per second on both reference machines. A 100,000-file repo parsed inside the budget. The web layer draws over the scene and forwards input inside its budget on macOS, Windows and Linux. If a budget fails, the design changes before more is built. If only the overlay fails on a system, that system uses docked layout |
| M1 Map, 6 weeks | Walk, parse for TypeScript, Python and Rust, stable layout and lock file, five zoom levels, labels, picking, the interface shell in overlay and docked layouts, inspector, code panel, open in VS Code, 2D mode | Two runs give a byte-identical layout. Replaying 500 commits moves fewer than 2% of plots in any stretch of 100 commits, not counting files the commits themselves move to another directory. Five developers each find three named things in an unfamiliar repo |
| M2 Links, 6 weeks | Resolver, SCIP import, bundling, focus, blast radius, paths, cycles, unused code, search, the Git lenses | Accuracy targets in section 18.3 met on the test repos. Blast radius inside its budget |
| M3 Flows, 6 weeks | Adapters, entry points, flows, sequence export, error graph, risk markers, stack traces, coverage import. Go, C#, Java, C and C++. Editor templates verified | 90% of hand-counted entry points found. Risk markers at 95% precision on a labelled sample of 500 |
| M4 Learn, 5 weeks | Briefing, summaries, Ask with grounding, tours, glossary, notes, three depths | On 100 fixed questions per test repo, 85% of answers are fully cited and judged correct. No uncited claim reaches the screen |
| M5 Change, 5 weeks | Timeline, compare, pull request view, MCP server, agent watching, VS Code extension | 20 real pull requests reviewed in Atlas. One agent session followed live from start to finish |
| M6 Ship, 4 weeks | Accessibility pass, outline view, snapshots, web viewer, exports, installers, documentation | Every budget in section 19 green in CI. Signed installers on three systems. A newcomer completes the briefing and one tour with no help |

### 23.2 Test repositories

Every test runs against the same pinned commits of public projects, chosen to cover each archetype and scale.

| Covers | Repository |
| --- | --- |
| Web app, TypeScript | excalidraw |
| Web framework, Python | django |
| Library, Rust | tokio |
| Command-line tool, Rust | ripgrep |
| Game engine, Rust | bevy |
| Games, Godot | godot-demo-projects |
| Services, C# | aspnetcore |
| Framework, Java | spring-framework |
| Server, C | redis |
| Large Go codebase | kubernetes |
| Very large C codebase | linux |
| Scale test, C++ | chromium |

### 23.3 Kinds of test

| Test | Checks |
| --- | --- |
| Golden index snapshots | The graph for each test repo matches a reviewed snapshot |
| Layout determinism | Same input gives a byte-identical lock file on every system |
| Layout stability | Replaying history moves fewer than 2% of plots per 100 commits, not counting files the commits themselves move to another directory |
| Resolution accuracy | Edges compared with SCIP ground truth |
| Adapter fixtures | A small project per framework with a hand-written list of expected entry points and edges |
| Render comparison | Images along fixed camera paths match references within a tolerance |
| Performance benchmarks | Every budget, on every commit |
| AI grounding | Fixed questions, plus fixtures with wrong citations and with instructions hidden in repo files |
| Fuzzing | The parsers' input handling and the snapshot reader |
| Findability | Five people, unfamiliar repo, timed tasks, at M1, M3 and M6 |

### 23.4 Done means

1.0 ships when all seven gates have passed, every row in section 21 has a test, and the nine questions in section 3 can each be answered on every test repository in under a minute by someone who has never seen it.

## 24. Risks and what gets cut first

The project fails if the map is wrong, slow or confusing. Each risk has an early test and a fallback.

| Risk | Why it matters | Early test | Fallback |
| --- | --- | --- | --- |
| Call resolution is not accurate enough without a compiler | Wrong edges destroy trust in everything else | Milestone 2 measures precision and recall against SCIP on the test repos | Lean harder on SCIP import, and show fewer, surer edges |
| 3D is harder to read than 2D for real work | The core idea would be a gimmick | Milestone 1 user test: five developers find three things in an unfamiliar repo, in 3D and in 2D | Make 2D the default and keep 3D as the overview and presentation mode |
| Stable layout looks ugly as a repo drifts | People stop liking the picture | Replay 2,000 commits of each test repo and measure wasted area | Tune slack and offer re-survey sooner |
| 60 frames per second at 1,000,000 files is not reachable on integrated graphics | The headline promise breaks | Milestone 0 | Lower the instance cap and lean on merged tiles |
| The transparent web layer misbehaves over native rendering on some system | Panels would flicker, lose transparency or drop input | Milestone 0 proves it on macOS, Windows and Linux | Docked layout on that system: opaque panels beside the map instead of over it |
| AI answers are wrong or expensive | Bad answers are worse than none | Milestone 4 scores 100 fixed questions per test repo for grounded correctness | Ship AI as beta, and narrow it to explain-selection, which is the most reliable |
| Adapters are a long tail | Flows and bridges look empty on unknown frameworks | Count entry points found against a hand count on test repos | Publish the adapter format early and invite contributions |
| The category is crowded: 3D code cities, AI-drawn maps and code-graph servers all exist | Atlas could be seen as one more of them | Before milestone 1, run Mindwalk, Floorplan, Codemaps and CodeCharta on the test repos and record where each falls short | Lead with what none of them offers together: scale, stable geography, failure paths and grounded flows |
| Scope | One developer, many features | Each milestone has a hard acceptance test | The cut list below |

### Cut list, in order

If the schedule slips, features leave 1.0 in this order. Nothing above the line in section 1 is on this list.

1. Explored fog and reading-order ticks.
2. Agent session replay. Live watching stays.
3. Outage drill.
4. Authored tours. Generated tours stay.
5. Web snapshot viewer. Snapshot files still open in the desktop app.
6. Timeline playback. Compare stays.
7. Go, Java, C and C++ full support, falling back to tier 2 depth.
8. AI Ask. Explain-selection and summaries stay.

## 25. Prior art

The idea is not new, and the space filled up during 2026. 3D code cities, AI-drawn codebase maps and agent-session replays all exist today. None of the tools reviewed here combines a computed, stable map at large scale with flows, failure paths and learning in one local app. That combination is the bet.

### 25.1 Closest tools today

| Tool | What it is | Overlap with Atlas | Gap, from its own description |
| --- | --- | --- | --- |
| [Mindwalk](https://betterstack.com/community/guides/ai/mindwalk-ai-agent/) | Open-source local tool released July 2026. Draws a repo as a 3D city and replays Claude Code and Codex sessions on it | City metaphor, height by lines of code, agent replay on a timeline | The write-up describes no dependencies, call graph, flows or question answering |
| [Code City](https://github.com/realkaifmd/Code-city-) | A new open-source project. A 3D city from a GitHub repo, with roads for dependencies, git history, health analysis and a Gemini assistant | Very close on paper: city, connections, history, AI that highlights buildings | Early: ten commits and no releases. Analysis is described as Python AST plus the GitHub API |
| [Floorplan](https://github.com/haydenschmitty/floorplan) | A plugin for Claude Code and Codex. Scripts parse the code and the agent names the parts | Zoom levels down to endpoints, flows, a start-here tour, an Ask bar, a health check | Needs a coding agent to build and describe the map. Aimed at people who do not read code |
| [Codemaps](https://www.therundown.ai/tools/codemaps) | Cognition's question-driven, source-linked maps inside DeepWiki and Devin Desktop | Ask a question, get a map whose nodes jump to exact code | One generated map per question. It can go stale or misread a relationship. Private repos go through a hosted service |
| CodeCharta | Open-source 3D city of code metrics from MaibornWolff | Files as buildings, folders as districts, metrics as height and colour | Built for a big-picture view of code quality, not for connections or flows |
| CppDepend Smart Code City | A commercial 3D city for C++ with query highlighting and metric diffs | Query results lit on the city, before-and-after comparison | C++ only |
| [Celesketch](https://github.com/bootdotdev/celesketch) | A 3D architecture diagram that a coding agent draws through MCP | Visual appeal, nesting, watching a map being built | Agent-drawn, small by design, no link from nodes to source |
| Hosted repo-to-graph sites | Several sites turn a GitHub URL into a dependency graph with AI chat | Interactive map, questions answered with file citations | Hosted, 2D graphs, built for a quick look at a repo |

### 25.2 Older and adjacent

| Tool | Relevance |
| --- | --- |
| CodeCity | The research tool that established the city metaphor: districts and buildings sized by metrics |
| Sourcetrail | A symbol graph explorer beside the code. Atlas keeps one persistent geography instead of a new graph per click |
| CodeSee | Codebase maps and guided tours as onboarding |
| Gource | Repository history as animation |
| CodeScene | Hotspots from combining change history with code quality. The Hotspots lens follows the same idea |
| Understand | Deep static analysis with many diagram types, aimed at analysts |
| Sourcegraph and [SCIP](https://github.com/scip-code/scip) | Code search and precise navigation data. Atlas imports SCIP for exact edges |
| Tree-sitter code-graph servers | Symbol and call graphs for agents over MCP. Atlas takes the same parse-to-graph approach and adds a human interface |

### 25.3 What this means for Atlas

- A code city, and AI answers shown on a map, are no longer enough to stand out.
- Agent-session replay on a city already exists in Mindwalk. Atlas's agent view has to be live and part of a deeper map, or it adds nothing.
- The ground no reviewed tool holds together: a computed map with stable, shared geography; native speed at very large scale; connections with stated confidence; grounded flows; failure paths; and all of it local, with no project code run.
- Before milestone 1, Mindwalk, Floorplan, Codemaps and CodeCharta are each run on the test repositories, and what they do well and badly is written into this section.
- The review was a web search on one day. Something closer may exist that it did not find.

### Sources

Checked on 11 December 2026.

- [Mindwalk write-up, Better Stack](https://betterstack.com/community/guides/ai/mindwalk-ai-agent/), for its features, licence and release date.
- [Code City repository](https://github.com/realkaifmd/Code-city-), for its features, stack and maturity.
- [Floorplan repository](https://github.com/haydenschmitty/floorplan), for how its map is built and what it offers.
- [Codemaps overview, The Rundown](https://www.therundown.ai/tools/codemaps), for how Codemaps works and its stated limits.
- [WebGPU is now supported in major browsers](https://web.dev/blog/webgpu-supported-major-browsers), for browser and platform coverage, including what is still in progress on Linux.
- [SCIP Code Intelligence Protocol](https://github.com/scip-code/scip), for the list of indexers and the Rust bindings.
- [Tauri: Linux graphics issues](https://v2.tauri.app/develop/debug/linux-graphics/), for the WebKitGTK rendering problems and the advice to give WebGL paths a fallback on Linux.
- [wry wgpu example](https://docs.rs/crate/wry/latest/source/examples/wgpu.rs), which shows a transparent webview placed over a wgpu surface in one window.
- [Celesketch repository](https://github.com/bootdotdev/celesketch), read in full for the comparison above.

The rows for CodeCharta, CppDepend Smart Code City and the hosted repo-to-graph sites come from search results and were not opened. The descriptions of CodeCity, Sourcetrail, CodeSee, Gource, CodeScene and Understand are from general knowledge and were not re-checked.

## 26. Glossary

| Term | Meaning in this document |
| --- | --- |
| Adapter | A rule file that teaches Atlas one framework's entry points, resources and hidden connections |
| Archetype | The kind of software a unit is: web app, service, library, game and so on |
| Beacon | The light on a building that holds an entry point |
| Blast radius | Everything that depends on a selection, directly or through other code |
| Bridge | A connection that crosses a process boundary |
| Confidence | How sure Atlas is that a connection is real: Exact, Resolved, Likely or Possible |
| District | A unit drawn as a plate at the top level of the map, walled when it is deployable |
| Dock | An external dependency or service, drawn outside the city wall |
| Entry point | Where execution can begin: a route, command, handler, job, public function or test |
| Flow | One behaviour traced from an entry point to its last effect |
| Ghost | Generated or vendored code, drawn as a wireframe |
| Hub | A file used by more than 5% of the repo |
| Landmark | One of the ten buildings with the highest reach |
| Lens | A recolouring and re-heightening of the map that answers one question |
| Plot | The fixed piece of ground a file occupies |
| Reach | How many files depend on a file, directly or through others |
| Risk marker | A flag on code where a defined failure-prone pattern was found |
| SCIP | An open format for precise code navigation data produced by per-language indexers |
| Slack | Free space kept in each container so growth does not move neighbours |
| Snapshot | A single file holding a repo's map, with or without its source |
| Unit | A buildable or deployable piece of the repo: a package, crate, project or service |
| Cell | One square of the ground grid. The footprint of the smallest file, and the unit of height |
| Dependency edge | An imports, calls, uses type or inherits connection |
| Deployable | A unit that builds something which runs as its own process |
| Region | A group of units by top-level folder, used when a repo has more than 24 units |
