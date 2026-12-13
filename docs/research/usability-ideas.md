# Usability and search ideas (#340)

Research for Jon, 2026-12-13. Ideas only: nothing here changes the SDD, a decision or a plan. Each idea says whether the SDD or a planned story already covers it; where it does not, it is a proposal for Jon to rule on.

Sources read: `docs/SDD.md` (sections 1 to 4, 6 to 13, 15 to 19, 21), every record in `docs/decisions/` that touches the interface (0029, 0036 in particular), `docs/plan/backlog.md`, `docs/plan/m2-backend.md`, `docs/plan/m2-open-questions.md`, `docs/plan/QUESTIONS.md`, `docs/research/llm-context.md`, `docs/research/competitors.md`, the code in `ui/` and the mock backend on `main` at f5c41b2, the reference screenshots in `ui/e2e/__screenshots__` and `crates/atlas-shots/references`, and the back end in `crates/atlas-graph` (search, query) and `crates/atlas-render` (highlight). Ideas come from reasoning about Atlas and general knowledge of developer tools; no code, text or assets were taken from any tool.

## Contents

1. [How to read this](#1-how-to-read-this)
2. [Where Atlas is today](#2-where-atlas-is-today)
3. [Principles drawn from the SDD and Jon's rulings](#3-principles-drawn-from-the-sdd-and-jons-rulings)
4. [Search, in full](#4-search-in-full)
5. [Showing a set of things on the map](#5-showing-a-set-of-things-on-the-map)
6. [Other ideas: first minutes and orientation](#6-first-minutes-and-orientation)
7. [Other ideas: connections and consequences](#7-connections-and-consequences)
8. [Other ideas: big repositories](#8-big-repositories)
9. [Other ideas: small repositories](#9-small-repositories)
10. [Other ideas: people who do not read code](#10-people-who-do-not-read-code)
11. [Other ideas: experienced developers](#11-experienced-developers)
12. [Ideas considered and dropped](#12-ideas-considered-and-dropped)
13. [Ranked shortlist](#13-ranked-shortlist-top-10)
14. [Open questions for Jon](#14-open-questions-for-jon)

## 1. How to read this

Each idea has a short block:

- **Problem**: what the user cannot do or finds hard today.
- **On the map**: what the user does and sees.
- **Helps**: N = a developer new to the repository, E = an experienced developer, P = a person who does not read code (manager, designer, new hire in a non-coding role).
- **Back end**: what it needs that exists, is planned, or is new.
- **SDD**: the section or issue that already covers it, "partly", or "new".
- **Size**: S (a few days, one story), M (one to two weeks, two or three stories), L (more).
- **Budgets**: risk against SDD 19: 4,000 building instances, 150 ribbons, 60 labels, 200 draw calls, 16.6 ms frame, 30 ms to first search results, 100 ms panel update, 16 ms selection to lit connections.

Sizes are guesses from reading the code, not estimates from a plan. Nothing was built or measured for this document.

## 2. Where Atlas is today

What the user has on `main` (M1 interface stories merged, M2 back end in progress):

- **Panels** (seen in the mock backend at `?mock=small`, `inspector`, `big` and others): identity bar with repository name, branch, breadcrumb and zoom ladder (#130); tool rail with one tool, Lenses, offering Structure and Size (#135); legend with a shape key (#135); minimap with a view frame and a reset-rotation button (#134, decision 0036); inspector with tabs and an Overview for files and symbols (#138), module and district overviews in progress (#139); Code tab with highlighting (#140, editing in #144); status area (#136); hover card (#131); Open in editor (#146).
- **Map** (references in `crates/atlas-shots/references`): districts as coloured plates, buildings by kind, floors from symbols, labels, Night and Blueprint themes, 2D mode, a selected tower drawn in the accent colour.
- **No search box.** Search and Ask are deliberately absent regions (`ui/src/regions/Regions.tsx`): search is M2, Ask is M4.
- **Highlight is two ids.** The renderer draws one hovered and one selected pick word (`Renderer::set_highlight(hover, selected)`). Showing many matches at once, the heart of Jon's example, needs a new capability (section 5).
- **Back end ready for search:** fuzzy name search over every file and symbol name, ranked by match tier then reach (#316, `crates/atlas-graph/src/search`). Measured in the cloud container only at 1,000,000 files and 11,000,000 names: 21 to 28 ms median for typed prefixes on four threads, worst 53 ms, 702 MB of memory (QUESTIONS, "Name search (#316)"). Not measured on Jon's machines.
- **Back end in progress:** full-text index of identifiers split into words, comments and strings per symbol (#315); edges and reach (#297, #301 onward, #311 merged); blast radius and path between (#310 merged, about 1 ms p99 on a synthetic graph in the container); git history, authors, churn and changes-with (#313 merged, #314 open).
- **Planned later:** adapters, entry points and resources (M3), the briefing, tours, glossary and AI (M4), compare and pull requests (M5), outline view, coach marks and the snapshot viewer (M6).

![The interface today in the mock backend: identity bar, Lenses panel, minimap and legend. The map itself is drawn natively and is not in a browser screenshot.](usability-ideas/now-mock-small-lenses.png)

## 3. Principles drawn from the SDD and Jon's rulings

These shaped which ideas survived.

1. **Every mark means something** (SDD 1). Decision 0036 removed the compass because a map of code has no north. A new mark needs a legend line that says what it measures, or it does not ship. This rules out decorative result markers, glows for emphasis alone, and confetti-style feedback.
2. **Never claim more than the analysis knows** (SDD 6.2, 8.6). Search results that come from a name match must say so, and must not be presented as "this is the database code".
3. **Useful with AI off** (SDD 1). Every search idea below works without a model; a model only widens the query.
4. **Fixed screen budget** (SDD 19). Showing "everything related" in a 1,000,000-file repository has to be done with dimming, counts and aggregates, not with more objects or labels.
5. **Geography never changes for a question** (SDD 9). Search, like a lens, recolours and dims; it never moves buildings or filters them out of the layout.
6. **One box** (SDD 10). The search box is already the command box. New query types go into it, not into new boxes.

## 4. Search, in full

Jon's example: type a variable name, a design pattern or a plain word such as "API" or "database", and the map highlights everything related so the user can click into it. This is the single most useful thing Atlas can add for all three audiences: it turns "fly around and look" into "ask and be shown".

![Mockup of a topic search for "database": grouped results with the reason each matched, counts on districts, matches lit and the rest dimmed, marks on the minimap, and a legend line. Invented data; not the renderer.](usability-ideas/search-mockup.png)

### 4.1 What the user can type, and what each finds

SDD 10 already lists names, `text:`, `route:`, `table:`, `env:`, `@person`, questions with AI on, and commands. This section keeps those and adds topics (plain words) and pasted locations. Every query type runs in the same box; no prefix is needed for the common cases, and the result list says which kind of match each row is.

| The user types | Kind | What it finds | Back end | SDD |
| --- | --- | --- | --- | --- |
| `parseConfig`, `OrderRepo`, `retry` | Name | Files and symbols by fuzzy name, ranked by tier then reach | #316 (done) | 10, planned M2 Search epic |
| `src/api/`, `handlers/checkout` | Path | Files and folders by path | #316 (a query with `/` matches paths) | 10 |
| `Order::total`, `cart.add` | Qualified name | Symbols by qualified name | #316 | 10 |
| `text:connection refused` | Text | Identifier words, comments and strings, phrases confirmed against the file | #315 (in progress) | 10 |
| `database`, `API`, `login`, `payments` | Topic | Code that does this kind of work, with the reason for each match (4.3) | New: a topic table plus queries over existing data | **New** |
| `singleton`, `observer`, `factory` | Pattern | Code named like, or shaped like, a design pattern (4.4) | New: name rules first, tree-sitter rules later | **New** |
| `route:/checkout`, `table:orders`, `env:DATABASE_URL` | Entry point or resource | From adapters | M3 adapters | 10 |
| `@sam` | Person | Code that person owns | #314 (history), CODEOWNERS not yet planned (m2-backend "Not covered") | 10 |
| `src/cart.ts:42`, a stack trace, a commit hash | Pasted location | The file and line, the trace as a path, the commit's files | Parsing in the interface; trace matching M3 (SDD 8.5) | Partly: 8.5 for traces |
| `Where is checkout handled?` (AI on) | Question | Answer with citations, highlights the cited code | M4 | 10, 12.1 |
| `blueprint`, `2D`, `Churn` | Command | Lenses, tools, settings | Interface only | 10 |

**How the box decides.** Names and paths run on every keystroke (the 30 ms budget applies to them). Text and topic queries start after a short pause (about 150 ms) and stream into the list below the name results, so the box never waits for the slower queries. A row of chips under the box shows which kinds are on (Names, Text, Topic, Pattern) and lets the user turn one off. Prefixes stay as shortcuts that pick one kind.

### 4.2 Name and text search (planned; the user-facing parts)

The back end is built or in progress (#316, #315). What the interface story needs, beyond the SDD's one line "results preview on the map as you move through the list":

- **Groups in the list:** Files, Symbols, Text hits, Topics, Entry points, Commands; at most 8 rows per group with "show all N" to expand. Each row: name, path in mono and quiet text, the unit's colour swatch (same Okabe-Ito colour as the district plate, so the eye links row and map), and one metric (reach for code, line for a text hit).
- **Matched characters bold** (the matcher already returns highlight positions: `search/mod.rs` keeps up to a fixed number per hit).
- **Text hits show the line** with the words marked, up to three lines per hit (#315 returns line numbers from the phrase re-check).
- **Preview on move, fly on Enter** (SDD 10). Preview is a short camera move only when the target is off screen; when it is on screen, preview only lights it, so arrowing through the list does not make the city swim.
- **Empty query** shows recent searches, saved searches and the landmarks (an empty query to #316 already returns the highest-ranked entries).
- **No results** says what was searched ("No file or symbol named like 'paymnt'. Text search found 3 comments.") and offers the nearest names. Never a blank panel.

Size M (the search region, the list, keyboard handling, preview). Budgets: the list is HTML, so no render cost; preview reuses `flyTo` and the hover highlight. The 30 ms budget is at risk on large repositories with one thread (47 to 82 ms median in the container): the app should run name search on the index pool split into ranges, which #316's `search_range` and `TopHits::merge` were built for.

### 4.3 Topic search: plain words such as "database" and "API"

**Problem.** A newcomer, a designer or a manager does not know the names in the code. They know what the software does: it stores orders, it has an API, it sends email. Name search cannot help them, and full-text search for "database" finds only the comments that use that word.

**Idea.** A topic is a plain word that Atlas expands into evidence it can check without running code. Atlas ships a topic table as data (like adapters, SDD 5.4), and every result shows which evidence matched, so the user can judge it.

**Evidence, strongest first.** For "database":

| Evidence | Example | Where it comes from | Exists |
| --- | --- | --- | --- |
| Talks to a data store | A reads or writes edge to a table or a database dock | Adapters (SDD 5.4, 6.1) | M3 |
| Is a data definition | Hall-shaped files: schemas, models, migrations | Kind of file (SDD 4.1) | Yes, M1 |
| Imports a database library | `sqlx`, `diesel`, `pg`, `prisma`, `sqlalchemy`, `psycopg`, `mongoose`, `redis` | Manifests and import references; the topic table lists package names per ecosystem | Manifests: M1 walk; references: #298, #299 |
| Is in a folder named for it | `db/`, `database/`, `migrations/`, `models/`, `repositories/`, `schema/` | Paths | Yes |
| Is named for it | Identifier words `db`, `database`, `sql`, `query`, `repository`, `store`, `persist`, `table` | Split identifier words (#315) and names (#316) | In progress |
| Is described as it | Comments and doc comments that say "database" or a synonym | Comment column of the text index (#315) | In progress |
| Is the project's own word for it | Glossary terms that co-occur with the topic's words | Glossary (SDD 11.5) | M4 |

For "API": HTTP route entry points and `sends` and `receives` edges (M3), folders named `api/`, `routes/`, `handlers/`, `controllers/`, `endpoints/`, imports of server frameworks (`express`, `fastify`, `axum`, `actix`, `fastapi`, `flask`, `django`, `gin`, `spring`), OpenAPI, GraphQL and Protobuf files (SDD 5.3 reads them), and identifier words `api`, `route`, `endpoint`, `handler`, `request`, `response`.

A first topic table of about 30 topics covers most of what people ask: data storage, API, user interface, screens, authentication, payments, email and notifications, configuration, logging, errors, tests, build and deployment, background jobs, caching, files and uploads, search, permissions, analytics, internationalisation, networking, security and secrets, scheduling, state, messaging and queues, maths and geometry, rendering and graphics, audio, input, command line. Each entry is a TOML block of words, folder names, package names per ecosystem, file kinds, edge kinds and entry-point kinds. A project can add or override topics in `.atlas/topics.toml`, which a team commits ("in this repo, 'ledger' means payments").

**Confidence, shown like edges.** Results group by strength, borrowing SDD 6.2's honesty:

- **Strong**: adapter, edge, dependency or file-kind evidence ("imports sqlx", "writes table orders", "data definition").
- **Likely**: folder or name evidence ("folder migrations/", "name contains db").
- **Mentioned**: comment or string evidence only.

The map draws Strong and Likely as matches; Mentioned is in the list and on the minimap only, unless the user turns it on. Each row lists its evidence as chips; clicking a chip ("imports sqlx") narrows the search to that evidence.

**Spread, one hop.** "Show what uses it" (off by default) adds files that depend directly on the strong matches, drawn dimmer. That is blast radius at depth 1 (#310), so "what touches the database" is one toggle on top of "what is the database code". It must be labelled as such in the legend.

**With an AI model.** The model never decides what matches. It only widens the query: given the user's words and the project's glossary terms, it proposes extra words and package names ("ledger, invoice, stripe"), which appear as editable chips and are then searched deterministically. The research for decision 0029 found that a model writing likely identifiers into the query let plain keyword search match or beat dense retrieval (`docs/research/llm-context.md`, the BM25 note in its section on retrieval). If local embeddings pass their M4 experiment (decision 0029, item 1), they become one more evidence row ("similar to the topic description"), labelled as such. A question in the box still goes to Ask (SDD 12.1); topic search is the "show me on the map" path, Ask is the "tell me" path.

**Who it helps.** P most of all (the only way they can start), N (the fastest way to a starting point), E (finding the persistence layer in an unfamiliar service).

**Back end.** New: a topic table and loader (data, like adapters); a topic query that runs the evidence queries and merges them with reasons. Existing or planned inputs: kind of file (M1), paths (M1), names (#316), identifier words and comments (#315), references to packages (#298, #299, #301), dependency manifests (M1 walk), edges and resources (M3), glossary (M4). The topic query should live beside search in `atlas-graph` (it must also run in the WebAssembly snapshot viewer) with the file reads for evidence lines in `atlas-index`, as #315 does.

**SDD.** New. SDD 10 has no row for plain words without AI, and SDD 12.1's "Tour me: a topic, such as authentication" needs AI. Topic search makes "a topic" a deterministic query.

**Size.** M for a first version on what exists by the end of M2 (kinds, paths, names, identifier words, comments, package imports); S per later evidence source as adapters (M3) and the glossary (M4) land; S for AI widening in M4.

**Budgets.** No new objects: matches are drawn with the highlight set of section 5. Time: each evidence query is an index lookup (names, FTS5, kinds, a package-to-files table); the merge is linear in matches. It cannot all fit in 30 ms on a large repository, so topics stream after name results (4.1). Memory: a package-to-importing-files table, small next to the name index. Risk: false positives from short words (`db` inside `dbg`); the topic table matches whole identifier words, not substrings, which the split words of #315 allow.

### 4.4 Pattern search: "singleton", "observer", "factory"

**Problem.** Experienced developers think in patterns ("where is the event bus?", "is there a plugin registry?"). Students learning from a real codebase want to see one.

**Idea, in two honest steps.**

1. **Named like** (S): rules over names and inherits edges. `*Factory`, `create*` returning a type; `*Observer`, `*Listener`, `subscribe`, `on*`, `emit`; `*Builder` with methods returning `Self`; `getInstance`, `instance()`, `shared`; `*Adapter`, `*Visitor` with `visit*`; `*Strategy`, `*Plugin`, `register*`. Results are labelled "named like a factory".
2. **Shaped like** (M to L, later): tree-sitter rules per language, stored like risk rules (SDD 8.2, `rules/<language>/`): a class with a private constructor and a static instance field; a type whose methods each return the same type; a map of string keys to handler functions (a registry); an interface with many implementations (inherits edges, M2). Labelled "shaped like a singleton", with the matched lines.

Who: E, N (students in particular). Back end: names (#316), inherits edges (the resolvers, #302 to #305), later a rule runner shared with risk markers (M3). SDD: new; SDD 8.6's honesty rules apply directly ("never infers a risk from a name"), which is why step 1 must say "named like". Size: S then M to L. Budgets: as topic search. Risk: pattern words are vague; a small fixed set (about 12) with clear rules is better than a long list that often misleads.

### 4.5 Pasted locations

**Problem.** People arrive with something in hand: a path and line from a log, a stack trace from a bug report, a commit hash from a chat, an `atlas://` link.

**On the map.** Paste into the box; Atlas recognises the shape and offers one row: "Go to src/cart.ts line 42", "Show this trace as a path (12 frames, 9 matched)", "Show the 7 files changed in a1b2c3d", "Open atlas://…". Enter does it.

Helps E and N. Back end: path and line need nothing new (`flyTo` plus the code panel); trace matching is SDD 8.5 (M3); commit files need #313's per-commit changes. SDD: partly (8.5 "Paste a stack trace"; 15.4 links). Size S for paths, links and commits; the trace part is the M3 story. Budgets: none.

### 4.6 Moving through results

- **Next and previous result on the map** (N / Shift+N while results are kept): the camera steps through results in list order, the same way a reader steps through find-in-page. Helps everyone; S; no budget cost. New.
- **Frame all results**: one key frames the smallest view that holds every match (or every district with matches). S; uses the camera only. New.
- **Keep on map** (Shift+Enter, or a pin button on the list): the results stay lit while the user flies, opens files and changes lenses, until Esc or a new search. The legend gains a line naming the search (5.4). S once the highlight set exists. New.
- **Group by district**: the list can switch from relevance order to districts with counts ("db 21, api 14, jobs 3"), each district row flying there. S. New.
- **Show as table**: the full result set as a sortable table (path, kind, district, evidence, reach, churn), exportable as CSV like the SDD 15.3 lists. This is the outline view (SDD 17.4) filtered by the search, so it doubles as the accessible route to search results. M (shared with the outline view). Partly planned (17.4, M6).

### 4.7 Saved and shared searches

- **Recent searches** in the empty box (personal, in the cache). S. New (implied by SDD 10's single box).
- **Saved searches** as part of lens presets (SDD 9: "a lens plus a filter plus a camera position can be saved, named, and committed in `.atlas/`"). A preset gains an optional query, so a team can commit "Payments code" or "Everything that touches the database" for newcomers. S. Small addition to planned presets (M2 Lenses epic).
- **Links that carry a search**: `atlas://<repo>/?q=database&kind=topic` (SDD 15.4 links already carry lens and view). S. Small addition, M6.
- **Search as a tour stop**: a tour stop's highlight (SDD 11.2: "a camera position, a highlight, a code range") can be a saved search, so "How data is stored" can be a one-stop tour that lights every data file. S. Small addition, M4.

### 4.8 Search on big and small repositories

- **Big** (100,000 to 1,000,000 files): names stream first; topic and text results are capped per group with true totals shown ("first 200 of 4,812"); the map shows counts per district rather than lighting thousands of buildings at once (section 5 explains why that is still readable). A **scope chip** "In this district" limits search to the district under the camera, which is what a developer in a monorepo usually wants. Name search memory (702 MB at 1,000,000 files in the container) is the biggest risk; if Jon chooses to index only exported or top-level symbols (QUESTIONS, #316 row), topic search still works because it relies on files, paths and words, not on every symbol name.
- **Small** (under a few hundred files): results are few, so every match can carry its label (well inside 60), and the list can show all results without groups. Topic search is most useful here for P users: a 50-file app often has one `db.ts` and one `api/` folder, and the topic finds them by name and import at once.

## 5. Showing a set of things on the map

Search, topics, legend filters, blast radius, owners and tours all need the same thing: light a set of buildings, dim the rest, and say how many there are where. Building it once is the most valuable piece of infrastructure in this document.

### 5.1 The highlight set

**Problem.** The renderer can light one hovered and one selected id (`set_highlight(hover, selected)`). SDD 6.5 Focus ("dim the rest") and Blast radius need many.

**Idea.** A highlight set: a list of file ids (and optionally symbol ids) with a strength each (match, related, none). Three ways to draw it, cheapest first:

1. **As a temporary lens**. Each instance already carries two sets of colour and height, blended on the GPU (SDD 18.5 "Lens changes"). A "search lens" writes matches at their current lens colour and full brightness, and everything else at a dimmed, desaturated version of the same colour, then blends with the existing 400 ms tween. No new shader path; cost is one lens set rebuild (the lens set timing test in `crates/atlas-scene/tests/lens.rs` measures this at 1,000,000 files; I did not read a number for this document). Heights stay as the active lens has them, so geography and the skyline do not jump.
2. **As an instance flag**. One bit in the instance `flags` word (bits 0 to 3 are used for shape and hatched roof) marks a match; the shader dims everything without the bit. Cheaper to change than a lens set, but needs a scene diff per change and a shader change.
3. **As a GPU table** keyed by pick word. Most flexible (several strengths), most work.

Recommendation: start with 1, since it reuses the lens blend and keeps the active lens's meaning visible on matches; move to 2 if rebuild time on large repositories is too slow for typing.

**Floors.** SDD 4.1 already says "A lit band is part of the current highlight". At Symbols and Code level, matching symbols light their floor bands, so a name or text match in a 2,000-line file points at the floor, not just the building.

**Merged blocks.** At Systems and Modules level, far tiles draw one merged block per module (SDD 18.5). A block with matches takes the match colour scaled by the share of its files that match, so a district with 21 matches out of 30 files glows and one with 1 in 3,000 barely does. The count goes on the label (5.2).

Helps everyone. Back end: scene support for a highlight set; an API command `setHighlightSet` and an event. SDD: partly (6.5 Focus and Blast radius imply it; 4.1 lit bands). Size M. Budgets: no extra instances or draw calls; a lens set rebuild per search change (measure on the 1,000,000-file city before choosing option 1 for live typing; preview while typing can light only the hovered row, and the full set applies on a pause).

### 5.2 Counts on districts and modules

At Systems and Modules level, a district or module with matches shows a count after its name ("db · 21"). The label exists already (district labels always show at levels 1 and 2, SDD 10), so this uses no extra label slot. Districts with no match keep their label but dimmed. S. New, small addition to the label code. Budgets: none.

### 5.3 Minimap marks

The minimap is drawn by the web layer (`ui/src/regions/minimap/draw.ts`), so marks there cost nothing against the GPU budgets. Each match is a dot at its building's position; at large counts, dots merge into a density tint per district rectangle. The user sees at once where results are, including off screen, and can click a dot to fly there. S. New. Budgets: none (HTML canvas); a few thousand dots are cheap for a 2D canvas.

### 5.4 The legend says what is lit

While a set is shown, the legend gains a first line: "Search: database (topic). Lit: 38 files in 3 districts. Dimmed: everything else." with a clear button. This keeps "every mark means something" true for the dimming itself. S. New, small addition to the legend (#135).

### 5.5 Labels for results

While results are kept, result labels take priority over ordinary file labels in the greedy placement (SDD 18.5), capped at about 12 so landmarks and district names survive. The top result's label is always placed when its building is in view. S. Small addition to label priorities. Budgets: stays inside 60 labels and the 0.5 ms placement budget, since only priorities change.

### 5.6 What not to draw

- **No new beacons for results.** Beacons mean entry points (SDD 4.1). Reusing them for search would break the legend.
- **No pulsing or glow for attention.** Motion must carry data (SDD 4.4).
- **Off-screen arrows** (an arrow at the edge of the screen pointing to results out of view) were considered; the minimap dots and district counts do the same job without new marks on the map. Left out unless testing shows people miss results.

## 6. First minutes and orientation

### 6.1 Briefing without AI, earlier

- **Problem.** On first open the user sees a city and nothing tells them what it is. The briefing (SDD 11.1) answers this but is planned for M4 with the AI features.
- **On the map.** With nothing selected, the inspector shows the briefing: shape (archetypes, languages, counts), landmarks, how to run it, outside world, where the action is, who to ask, watch out. Every row flies to its place.
- **Helps** N, P, E.
- **Back end.** All rows except "What this is" are computed: index counts (M1), landmarks (#311), manifests and scripts (walk), git activity and owners (#314), cycles (#311). Front doors and main flows wait for M3; their rows say "after entry points are found" rather than being hidden.
- **SDD** 11.1 (M4). Pull forward the computed rows to the end of M2, when their data exists. The "Nothing selected" overview of #139 is the natural place.
- **Size** M. **Budgets** panel only, inside 100 ms if the rows are computed at index time.

### 6.2 "Show me around": a deterministic first tour

- **Problem.** Generated tours (SDD 11.2) need AI. Without AI, a new person has no guided start until a teammate records a tour.
- **On the map.** A button on the briefing: "Show me around". Five to eight stops computed from the index: the whole city with districts named in role order (SDD 4.3 already orders districts by role), the biggest district, the top three landmarks ("214 files depend on this"), the main entry point (M3), where the action is this month, the tests. Each stop's text is a sentence template filled with facts (6.4).
- **Helps** N, P.
- **Back end.** Tour playback (M4); the stop list is a pure function of the briefing data.
- **SDD** new; 11.2 has authored and AI-generated tours only.
- **Size** S once tour playback exists; M if it comes before.
- **Budgets** none beyond normal flights (900 ms each, SDD 4.4).

### 6.3 Legend that points

- **Problem.** The shape key in the legend says "Hall: data definitions", but the user cannot see which buildings those are without hunting.
- **On the map.** Hovering a legend entry lights every building of that kind (the highlight set); clicking keeps it, with the count ("Halls: 41 data definitions"). The same works for colour entries in categorical lenses (hover "core" to light that unit) and ranges in sequential lenses (hover the top fifth of the Size ramp).
- **Helps** P and N first; it teaches the legend by showing it.
- **Back end** highlight set (5.1); kinds and lens values are already in the scene.
- **SDD** partly: 9 "Range filter" is the click-and-drag form for sequential lenses (M2 Lenses epic). The hover form and the shape-key form are new.
- **Size** S after 5.1. **Budgets** as 5.1.

### 6.4 Facts in plain sentences

- **Problem.** "Reach 214, fan-in 12, churn 9" means nothing to a designer and little to a newcomer.
- **On the map.** The hover card and the Overview add one or two sentences built from fixed templates: "214 other files depend on this, directly or through others. It changed 9 times in the last 90 days, by 3 people. Its tests are in `cart.test.ts`." No AI; the numbers come from the index; each number links to the list behind it.
- **Helps** P, N; E reads it faster than a table too.
- **Back end** metrics that exist or are planned (reach #311, history #314, tests edges from the lens story, Q23). Templates live in the string catalogue (SDD 17.6) so they can be translated later.
- **SDD** partly: 11.4 "Plain" depth is for AI summaries; 12.4 says an ungenerated summary shows the doc comment. Template sentences with AI off are new.
- **Size** S. **Budgets** none.

### 6.5 District role names

- **Problem.** A district called `crates/atlas-scene` or `packages/core` says little to someone who does not know the stack.
- **On the map.** At Systems level, a district label gets a quiet second line with its archetype in plain words: "Web front end", "Service", "Library", "Tests and tools" (SDD 5.2 archetypes).
- **Helps** P, N.
- **Back end** archetype detection (M3).
- **SDD** partly: 5.2 detects archetypes and 17.1 shows them in the district overview; the label line is new.
- **Size** S. **Budgets** same label slot, two lines; check label placement still fits 0.5 ms.

### 6.6 Coach marks and a help sheet

SDD 17.6 plans four coach marks (move, zoom, select, ask) for M6. Pull the move, zoom and select marks forward to M2 with search ("Press Ctrl+K to find anything") as the fourth until Ask exists, and add a "?" key that shows every shortcut (SDD 17.2 has the table already). S. Planned (17.6), pull forward.

## 7. Connections and consequences

### 7.1 Focus and dim, first among the M2 map stories

SDD 6.5 Focus: select anything to light its inbound and outbound edges and dim the rest. This is the highlight set (5.1) plus ribbons. It is planned in the M2 "Connections on the map" epic; it should be the first of those stories, because search, legend filters and blast radius reuse it. Planned; pull forward within M2. Size M. Budgets: the 150-ribbon cap and 16 ms selection-to-lit budget (SDD 19).

### 7.2 Blast radius by depth

- **On the map.** "What breaks if I change this?" lights direct dependants brightest, depth 2 dimmer, depth 3 dimmest, with counts per district on labels (5.2) and per depth in the legend ("12 direct, 48 at depth 2, 190 at depth 3").
- **SDD** 6.5 Blast radius (planned M2 Tools epic). Depth shading and counts on labels are small additions. Back end #310 (done). Size S on top of the tool. Helps E, N; P understands "how many things depend on this" when phrased as 6.4 does.

### 7.3 Connections in words

Hovering a ribbon or arc shows "`checkout.ts` calls `payments.ts` 14 times (Resolved)", with confidence in plain words ("Atlas is sure", "probably", "one of several candidates") next to the SDD's level names. SDD 17.1 plans a Connection overview; the plain confidence words are a small addition. S. Helps P, N.

### 7.4 "Usually changed together"

When a file is selected, the inspector lists files that historically change with it (changes-with edges, SDD 6.1, #313 and #314): "When this file changes, `cart.test.ts` also changes 80% of the time." Shown in the History tab already planned; a one-line hint on the Overview is the addition. S. Helps E (what else to edit), N.

## 8. Big repositories

### 8.1 Isolate a district

- **Problem.** In a monorepo of hundreds of units, a developer works in one district and the rest is noise.
- **On the map.** "Isolate" on a district (key I): every other district drops to ghost plates (outlines only, no buildings), search and lenses are scoped to the district, the minimap shows the district's frame. Esc restores.
- **Helps** E most, N in monorepos.
- **Back end** a scope filter in the scene selection; search scope (4.8).
- **SDD** new.
- **Size** M. **Budgets** reduces instances; ghost plates are fewer objects than buildings.

### 8.2 Kind filters from the shape key

Clicking a shape in the legend's shape key toggles that kind off (tests, config, docs, assets): those buildings become ghost footprints, keeping geography. One click answers "show me only source code". S after 5.1. Partly planned as the range filter (SDD 9) for sequential lenses; kind toggles are new. Helps E, P.

### 8.3 Progress and "where am I in this big thing"

District labels at Systems level gain a size hint ("api · 1,240 files"), and the breadcrumb shows the share of the repository in view ("Modules · 3% of files in view"). S. New. Helps N in large repos. Budgets: same label slot.

### 8.4 Symbols on demand, said plainly

SDD 17.3 "Very large repo: symbols indexed on demand, with a progress meter per district". Search and topic results in a district whose symbols are not yet indexed should say so ("names in `drivers/` are still being indexed; files are searchable now") rather than look complete. S. Small addition to the search story. Helps E.

## 9. Small repositories

### 9.1 Everything labelled

Under about 60 files, every building can carry its name at Files level within the 60-label budget. SDD 4.2 already opens small projects at Files level; label placement should then prefer all file labels over nothing. S. Small addition to label priorities. Helps P, N.

### 9.2 The whole project as a list

For small repositories the briefing (6.1) can list every file grouped by folder with one plain line each (doc comment or first comment line, SDD 12.4's fallback), so a newcomer can read the project's table of contents in one screen. S. New. Helps N, P.

### 9.3 Single-file and tiny-project mode

SDD 4.2 plans "a single file opens at Symbols, and its functions become the city". Topic search and the plain facts (6.4) apply unchanged. Planned. Mentioned so the search story does not assume districts exist: counts on districts (5.2) fall back to counts on modules or files.

## 10. People who do not read code

### 10.1 Lenses as questions

- **Problem.** "Churn", "Hotspots", "Knowledge risk" are jargon. SDD 3 lists the questions Atlas must answer; the lens list should speak in them.
- **On the map.** The Lenses panel lists questions with the lens name second: "What changes most? (Churn)", "What is risky to change? (Hotspots)", "Who knows this code? (Owners)", "What depends on one person? (Knowledge risk)", "What is tested? (Tests)". The panel already has a one-line description per lens (#135); this changes the headline.
- **Helps** P, N. **Back end** none. **SDD** partly (9 names, 3 questions); wording is new. **Size** S. **Budgets** none.

### 10.2 Plain view

- **Problem.** A manager or designer wants the map, the lenses about people and change, and search by topic, without code-level detail.
- **On the map.** A "Plain view" switch in settings (or on first run: "Do you write code?"): the map stops at Files level (no floors, no code panel opening at level 5), labels use file names without extensions where unambiguous, the inspector leads with plain facts (6.4) and owners, the search box leads with topic chips (10.3), and AI answers default to the Plain depth (SDD 11.4).
- **Helps** P.
- **Back end** none new; it is presentation.
- **SDD** new (11.4 has Plain depth for AI text only).
- **Size** M. **Budgets** reduces work (no floors).
- **Risk** two modes double the interface states to test; keep it to the switches listed.

### 10.3 Topic chips and question starters

The empty search box shows chips for common topics ("Data", "API", "Screens", "Login", "Payments", "Tests", "Config"), only those that match something in this repository, with counts, and a few starters that map to deterministic actions: "What changed this week?" (Churn lens, 30-day window), "Who knows this?" (Owners lens), "Where does it start?" (entry points, M3). S once topic search exists. New. Helps P, N.

### 10.4 Share a view with someone who has no setup

SDD 15.2 plans the snapshot viewer (M6): a `.atlasmap` file opened in a browser, read-only, with structure-only mode that leaves out source text. For P users this is the main way in: a lead sends a snapshot and a link with a saved search ("everything about payments"). Saved searches in snapshots (4.7) are the addition. Planned; size of the addition S.

### 10.5 Pictures for documents

SDD 15.3 exports the current view as PNG or Blueprint SVG. With a search kept on the map, the export carries the dimming and the legend line, so a manager can paste "where payments code lives" into a slide with its legend. Planned (M6); addition S.

### 10.6 Team and ownership view

The briefing's "Who to ask" and the Owners and Knowledge risk lenses (SDD 9, M2 Git lenses) answer the questions a manager has. A preset named "People" (Owners lens plus knowledge-risk filter) on the rail makes it one click. S. Small addition to presets. Privacy: names come from git and stay local (SDD 20); a screenshot export should offer to hide names.

## 11. Experienced developers

### 11.1 Command palette

SDD 10 already folds commands into the search box. The addition is to make every rail tool, lens, theme, level and setting reachable there, and to show each command's shortcut in the row, so the palette teaches the keys. S. Planned (10); addition S.

### 11.2 Jump hints

- **Problem.** Keyboard users can move with Tab and arrows (SDD 17.2), which is slow across a busy view; issue #339 shows keyboard selection is already fragile.
- **On the map.** Press `;` and every labelled building in view shows a one- or two-letter hint; type it to select. Only labelled buildings get hints, so the 60-label budget bounds it.
- **Helps** E; also a strong accessibility aid.
- **Back end** label positions from the renderer to the web layer (screen positions of placed labels), or hints drawn by the renderer in the label pass.
- **SDD** new. **Size** M. **Budgets** label pass only.

### 11.3 Working changes glow

SDD 14.4 (M5) makes uncommitted changes glow. A first version needs only the git status of the working tree against HEAD, which #313's history code can read: changed files outlined, new files marked. Pull forward the simple form to M2 or M3; the compare animations stay in M5. S to M. Helps E, N ("what have I touched?"). Budgets: an instance flag or highlight set.

### 11.4 Find references on the map

The Code tab plans go to definition and find references (SDD 13.1). "Find references" should also light the referring buildings and floors on the map using the highlight set, with counts per district. S on top of 13.1 and 5.1. Helps E.

### 11.5 Search inside the open file's neighbourhood

A chip "Near selection" ranks results by graph distance from the current selection (one or two hops first), so `handle` finds the `handle` the current file actually calls. Uses edges (#297) and reach. S to M. New. Helps E.

## 12. Ideas considered and dropped

- **A search result marker or beacon** for top hits at far zoom: a new mark with no measure behind it, and beacons already mean entry points. District counts and minimap dots do the job (5.6).
- **Off-screen arrows**: decoration in most views; minimap covers it.
- **Free-form AI search that decides matches**: breaks "the map is computed" and the honesty rules. AI may widen a query only (4.3).
- **Filtering buildings out of the layout**: breaks stable geography (SDD 1). Ghosting keeps places.
- **A second search box for the inspector or code panel**: SDD 10 is one box; the code panel's own find-in-file (13.1) stays as it is.
- **Gamified exploration badges**: explored fog (SDD 11.7) already gives progress that carries meaning; badges would not.

## 13. Ranked shortlist (top 10)

Ranked by value to all three audiences for the work, and by how much else each one unlocks. The rank is the recommended build order.

### Already planned, pull forward

| Rank | Idea | Why now |
| --- | --- | --- |
| 1 | **Search box with name search, grouped results and map preview** (4.1, 4.2; SDD 10, M2 Search epic) | The back end (#316) is merged; this is Jon's lead example, and the M1 findability kit (#147) had to design its tasks to be "solvable without search". Needs the 30 ms budget held by splitting the search over the index pool on large repositories. |
| 3 | **Focus and dim, built as a reusable highlight set** (5.1, 7.1; SDD 6.5) | Every "show me everything related" idea depends on drawing a set. Built once, as a temporary lens, it serves search, the legend, blast radius, references and tours. |
| 5 | **Text search in the box** (4.2; SDD 10, #315) | Finishes the planned search; identifier words make `parse json` find `parseJsonFile`, and comments feed topic search. |
| 8 | **Briefing without AI, at the end of M2** (6.1; SDD 11.1) | Its rows are computed from data M2 already produces; it answers "what am I looking at" for all three audiences on first open. |

### Small additions to planned work

| Rank | Idea | Why |
| --- | --- | --- |
| 4 | **Results kept on the map: counts on districts, minimap dots, a legend line, result labels first** (4.6, 5.2 to 5.5) | Turns search from "fly to one thing" into "see everything related", which is what Jon asked for. Uses existing label slots and the HTML minimap, so no budget risk. |
| 6 | **Lenses named as questions, and facts in plain sentences** (10.1, 6.4) | The smallest change with the largest effect for people who do not read code; no back end. |
| 7 | **Legend that points, and kind filters from the shape key** (6.3, 8.2) | Teaches the map by showing it, and "only source code" becomes one click; reuses the highlight set. |
| 9 | **Pasted locations and stepping through results** (4.5, 4.6) | Path and line, commit hash and `atlas://` links in the box; N and Shift+N through results. Cheap, and used daily by developers. |

### New, needs Jon's decision

| Rank | Idea | Why |
| --- | --- | --- |
| 2 | **Topic search for plain words** (4.3) | The only way a non-developer can start, and the direct answer to "type database and see it". Deterministic, explains every match, works with AI off, and gets better as adapters (M3) and the glossary (M4) land. Adds a row to SDD 10 and a shipped topic table. |
| 10 | **"Show me around": a deterministic first tour** (6.2) | A guided start without AI or a teammate, built from the briefing's data. Adds a tour kind SDD 11.2 does not have. |

**Next in line:** saved searches in presets and links (4.7), working changes glow (11.3), pattern search by name (4.4), Plain view (10.2), isolate a district (8.1), jump hints (11.2). Pattern search is vague beyond names, Plain view doubles the interface states to test, and isolate and jump hints each help mainly one audience.

## 14. Open questions for Jon

1. **Topic search.** Add plain-word topic search to SDD 10, with a shipped topic table (data, like adapters) and `.atlas/topics.toml` for project topics? Recommended: yes, with evidence chips and Strong, Likely, Mentioned groups.
2. **How matches look.** Matches keep their lens colour at full brightness and the rest dims (recommended), or matches turn the accent colour? The accent already means selection and flows (SDD 4.4), so using it for matches would blur the two.
3. **Topic search before adapters.** Ship topic search in M2 on kinds, paths, names, words, comments and package imports, and add adapter evidence (routes, tables) in M3? Or wait for M3 so "API" and "database" are strong from the start?
4. **Pattern search.** Name rules only ("named like a factory") for 1.0, with shape rules after 1.0? Or leave patterns out?
5. **AI widening of searches.** When AI is on, may the query text and glossary terms be sent to the provider to propose extra search words? Decision 0029 item 11 already allows paths and symbol names to be sent with a hosted model; this is a new kind of request.
6. **A deterministic tour.** Ship "Show me around", built from the briefing without AI, beside SDD 11.2's AI-generated tours?
7. **Plain view.** A separate switch for people who do not read code (map stops at Files level, plain facts first), or rely on question-named lenses and plain sentences alone?
8. **Order inside M2.** Build the highlight set as the first "Connections on the map" story, so the search story can use it? And should the search box ship before links are wired into the app (Q1 in `m2-open-questions.md`), ranking by size until reach is available?
9. **Name index at 1,000,000 files.** If the Mac measurement of #316 is over 30 ms or the 702 MB does not fit, which fallback (exported or top-level symbols only, short names only, on-disk index)? Topic search does not depend on the choice; symbol-level name search does.
10. **Search scope default.** Whole repository (recommended for most repos) or the district in view for very large ones?
