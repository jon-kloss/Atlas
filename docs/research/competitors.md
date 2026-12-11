# Competitor review: Mindwalk, Floorplan, Codemaps, CodeCharta

Issue #119. SDD 24 (risk "The category is crowded") and SDD 25.3 ask for these four tools to be run on the test repositories before milestone 1, and for what they do well and badly to be written down. This is that record. Decision 0012: Jon runs anything that needs an account. Rule 5 applies: ideas only. No code, asset, shader or data model from any tool is in this repository; the screenshots in `competitors/` show the public test repositories only. One accidental run broke this rule inside the container; see the Mindwalk run log.

Checked on 2026-12-11 by a story session.

## How to read this report

Every claim carries one of three marks:

- **ran**: the session ran the tool in its container and saw the result. The command is given beside it or in the run log below.
- **docs**: read in the tool's README, help text or release notes, not tried.
- **not checked**: neither. Usually because the tool needs an account or a host this container cannot reach. These wait for Jon's run sheet (`competitors/run-sheet-jon.md`).

The container: Linux, 4 vCPU Intel Xeon @ 2.10 GHz, 15 GiB memory, **no GPU and no display**. Browser views were drawn by headless Chromium (Playwright) with software WebGL (SwiftShader). **Frame rate was not measured for any tool**, and nothing here says anything about speed or feel on a real GPU. Times are wall-clock in this container and are not comparable with Atlas gate numbers.

Network: package registries and the Go module proxy were reachable. github.com (for downloads), betterstack.com, therundown.ai, cognition.ai, docs.devin.ai, docs.windsurf.com and deepwiki.com were not. GitHub pages for Floorplan, CodeCharta and Mindwalk were read through a page fetcher; the others could not be read at all.

## The tools

| Tool | Version reviewed | Licence | Upstream | Install route used | Status |
| --- | --- | --- | --- | --- | --- |
| Mindwalk | v0.5.0 (tag 2026-08-07, commit `68aeda67`). Also the build vendored in npm `@yassimba/pi-mindwalk` 0.1.1 (2026-07-16) | MIT (© 2026 Ricko Yu) | https://github.com/cosmtrek/mindwalk | `go install github.com/cosmtrek/mindwalk/cmd/mindwalk@v0.5.0` through the Go module proxy (the README's `curl … install.sh` route needs github.com, which was blocked) | **ran** on all four repositories |
| Floorplan | 0.11.0 (README badge; no release tag seen) | MIT (© 2026 Hayden Smith) | https://github.com/haydenschmitty/floorplan | Not installed: it is a Claude Code / Codex plugin and needs a coding agent to build the map; a story session must not install plugins into its own harness | **docs** only; on Jon's run sheet |
| Codemaps | Not determinable | Proprietary hosted service (Cognition) | DeepWiki and Devin Desktop; none of its pages could be reached from here | None | **not checked**; on Jon's run sheet |
| CodeCharta | `codecharta-analysis` 2.4.0 (`ccsh`), `codecharta-visualization` 2.11.0 | BSD-3-Clause | https://github.com/MaibornWolff/codecharta | `npm install codecharta-analysis@2.4.0 codecharta-visualization@2.11.0`. `ccsh` 2.4.0 refuses Java 21 ("needs Java 22 or newer"); Java 25 came from the PyPI wheel `jdk4py` 25.0.5.1. The visualization's prebuilt web app (`dist/bundler/browser`) was served as static files | **ran** on all four repositories |

Status per repository for the two tools the session could not run:

| Tool | ripgrep | excalidraw | django | linux |
| --- | --- | --- | --- | --- |
| Floorplan | On Jon's run sheet (two runs) | Not run: needs a coding agent and an account; left off the run sheet to keep it under an hour | On Jon's run sheet (optional, if time is left) | Not run: same reason as excalidraw |
| Codemaps | On Jon's run sheet (questions 2, 4, 5) | Not run: hosted, needs an account; left off the run sheet to keep it under an hour | On Jon's run sheet (all nine questions) | Not run: same reason as excalidraw |

What changed since SDD 25 was written:

- Mindwalk had five releases between 2026-07-11 and 2026-08-07. Since July it has a static full-repository map (`mindwalk map <repo>`), pi-agent sessions, subagent traces, and a session "judge" that sends a session summary to the user's own `claude` or `codex` CLI when asked (docs). No live watching is mentioned (docs). v0.5.0 caps the map at 10,000 files (ran; see below).
- CodeCharta now has an experimental **dependency parser** that gives file- and declaration-level import edges, a 2D "Dependencies" view with cycle badges, and git-based temporal coupling edges (ran). SDD 25.1's "not for connections or flows" is now half wrong: it shows connections, not flows.

## Run log

Repositories were fetched with `cargo run --release -p atlas-testrepos -- fetch ripgrep excalidraw django linux` into a scratch folder outside the repository (58 s in total). Pins: ripgrep 16.0.0 `669cb4c755db` (231 files, 2,379 commits of history: all of it), excalidraw v0.18.1 `a2ec2889babf` (1,116 files, 2,500 commits), django 6.1.4 `839abf0081a9` (7,089 files, 2,500 commits), linux v7.3 `c03c1a14507d` (96,080 files, **depth 1: a single commit**).

Duration and peak memory were taken with a small Python wrapper around each command: `subprocess.run` timed with `time.time()`, then `resource.getrusage(RUSAGE_CHILDREN).ru_maxrss` for peak memory.

### Mindwalk v0.5.0

`mindwalk build <repo> -o <file>` writes the map as JSON. `mindwalk map --no-open <repo>`, then `http://127.0.0.1:<port>/?map=1` in the browser, shows it. (With `--no-open` the printed address lacks `?map=1`; opened bare, the page lists the agent sessions it found on the machine instead of the repository map.)

| Repository | Ran | Time | Peak memory | Files in map | Notes |
| --- | --- | --- | --- | --- | --- |
| ripgrep | ran | 0.0 s | 13 MB | 230 of 231 | Draws in the browser at once |
| excalidraw | ran | 0.1 s | 14 MB | 1,116 | |
| django | ran | 0.4 s | 31 MB | 7,089 | |
| linux | ran | 0.8 s | 32 MB | **10,000 of 96,080** | The map is cut at 10,000 files by design (`maxMapFiles`, "past this the browser scene degrades"). The JSON carries `"truncated": true` and the page header says "partial map". The cut is breadth-first by folder level, so whole subsystems nearly vanish: 114 of the `arch/` files, 7 of `net/`, 5 of `sound/` survive, while `drivers/` keeps 5,196 |

The npm-vendored July build (0.1.1) had no cap: it mapped all 96,080 linux files in 3.1 s and 150 MB, and its Terrain view drew them (screenshot `mindwalk-0.1.1-linux-terrain.png`; its Tree view left linux off-screen). v0.5.0 has no Tree/Terrain switch in the map view.

Agent replay: not run on a test repository. The session has no Claude Code or Codex log of work on a test repository, so that part is on Jon's run sheet. One observation, by accident: opened without `?map=1`, v0.5.0 found this session's own Claude Code log in the container and replayed it on a map of the Atlas checkout, headless, with no error. **This broke the review's own rule that only public test repositories are given to a tool.** Mindwalk is local and nothing left the container, but the run should not have happened. The screenshot was deleted and is not in this pull request. Nothing below relies on it except the bare fact that a replay drew; the replay itself is judged from the docs until Jon's run.

Screenshots: `mindwalk-0.5.0-ripgrep.png`, `mindwalk-0.5.0-excalidraw.png`, `mindwalk-0.5.0-django.png`, `mindwalk-0.5.0-linux-partial.png`, `mindwalk-0.1.1-django-terrain.png`, `mindwalk-0.1.1-linux-terrain.png`. Frame rate not measured here.

### CodeCharta 2.4.0 / 2.11.0

Commands, run in a scratch folder with Java 25 on the `PATH`:

- `ccsh unifiedparser <repo> -o <name>-src.cc.json` (size, complexity, functions, code-smell counts per file)
- `ccsh gitlogparser repo-scan --repo-path <repo> --silent -o <name>-git.cc.json` (commits, authors, fixes, age, renames, temporal coupling)
- `ccsh dependencyparser <repo> -o <name>-dep.cc.json` (experimental: import edges)
- `ccsh merge <name>-src.cc.json.gz <name>-git.cc.json.gz <name>-dep.cc.json.gz -o <name>.cc.json`
- View: serve `node_modules/codecharta-visualization/dist/bundler/browser` with `python3 -m http.server 8811`, put the `.cc.json.gz` under it, open `http://127.0.0.1:8811/index.html?file=maps/<name>.cc.json.gz`.

| Repository | Source parse | Git log parse | Dependency parse | Merged file | Files drawn | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| ripgrep | 2.1 s, 242 MB | 2.8 s, 210 MB | 5.0 s, 251 MB, 194 edges | 46 KB | 109 parsed (122 non-code files skipped) | |
| excalidraw | 3.0 s, 272 MB | 7.7 s, 237 MB | 19.3 s, 1,032 MB, 2,552 edges | 255 KB | 546 parsed | |
| django | 6.8 s, 531 MB | 11.2 s, 1,385 MB | 15.9 s, 823 MB, 2,871 edges | 633 KB | 3,409 parsed (3,679 skipped as unsupported: templates, docs, data; 1 excluded by `.gitignore`) | Git parse also produced 2,310 temporal-coupling edges |
| linux | 217.8 s, 1,537 MB | 1,169 s (19.5 min), 3,464 MB, on a **one-commit** clone | **Failed**: out of Java heap at 19,580 of 66,201 files (30 %) with the default heap (about 4 GB), and at 97 % with a 12 GB heap after 827 s | 5.4 MB (source only) | 67,954 parsed | The viewer drew all 67,954 files; the capture was taken 90 s after load, JavaScript heap 391 MB. Load time not measured |

Retry (ran): with `JAVA_OPTS=-Xmx12g` the dependency parser got to 64,219 of 66,201 files (97 %) and ran out of heap again after 827 s, at 13.2 GB peak memory. The container has 15 GiB, so a larger heap was not tried. On this repository the import graph could not be built here.

Screenshots: `codecharta-ripgrep.png`, `codecharta-excalidraw.png`, `codecharta-django.png`, `codecharta-django-dependencies.png`, `codecharta-linux.png`. Frame rate not measured here.

### Stable geography between runs (ran)

The question Atlas cares about is not "same input, same picture" but "does a file stay where you learned it while the code changes". Both were checked on django, using the map at the pinned commit and at 100 and 500 commits earlier: `git -C django worktree add --detach ../wt100 HEAD~100` and the same with `HEAD~500` (first-parent ancestors, inside the 2,500-commit fetch).

Method. Mindwalk: `mindwalk build` on each tree; for every path present in both JSON files, the distance between the centres of its `rect` (x, z, w, d) is divided by the map's width. CodeCharta: `ccsh unifiedparser` on each tree, each file opened in the viewer at its default camera in a 1600 by 1000 window, screenshot after 15 s, map area cropped (x 320 to 1600, y 160 to 800), and pixels whose grey-level difference exceeds 24 of 255 counted (Pillow `ImageChops.difference`). The scripts were throwaway and are not in this repository.

- **Mindwalk**: the same tree gives the same map: two builds were identical apart from the timestamp. Across history it moves everything. Layout is `squarified-treemap-v1` with weight `sqrt(max(lines, bytes/4096, 16))`, so every edit that changes a line count re-flows its neighbours. Of the 7,068 files present at both commits, **all 7,068 moved** after 100 commits. Median centre shift 5.2 % of the map's width, 90th percentile 47.8 %, worst 68.6 %. After 500 commits: median 3.7 %, 90th percentile 53.2 %. v0.5.0 and 0.1.1 gave the same numbers. Visually (`mindwalk-0.1.1-django-stability-100.png`), `django/` and `docs/` stay roughly put while the `tests/` half reshuffles.
- **CodeCharta**: the layout is computed in the viewer, so it was compared as images. Same default view, same window, source metrics only. 0.9 % of map pixels changed after 100 commits and 4.9 % after 500. Top-level districts kept their place. Inside `tests/`, blocks visibly swapped places after 500 commits (`codecharta-django-stability-500.png`). File positions were not extracted, so this is a weaker measure than the Mindwalk one. Both tools use squarified treemaps; CodeCharta sizes by real lines of code and drops non-code files, which may be why it drifts less. That explanation was not tested.

Neither tool has anything like Atlas's lock file, slack or re-survey (SDD 4.3). Neither claims to keep places across commits.

## Comparison grid

Rows are the nine questions of SDD 3, then the extra rows the story asks for. "Atlas" is the design in the SDD, not a built product.

| Question | Mindwalk v0.5.0 | Floorplan 0.11.0 | Codemaps | CodeCharta 2.4 / 2.11 | Atlas (designed) |
| --- | --- | --- | --- | --- | --- |
| 1. Where am I, and what is this? | Partly (ran): folder tree as a radial tree, folder labels, file inspector. No description of what a part does | Yes (docs): agent-named parts, per-file descriptions, zoom from app to endpoint | Not checked | Partly (ran): folder treemap with metrics, explorer tree, file names. No description | Yes |
| 2. Where does a given thing happen? | No (ran): the map view has no search; the only filter is over sessions | Yes (docs): Ask bar answered by the user's coding agent | Not checked (SDD 25.1: a question gives a map linked to code) | Partly (ran): file-name and glob search in the explorer. No search by symbol or meaning | Yes |
| 3. What happens, step by step, when a user does something? | No (docs and ran: the map holds files and folders only) | Yes (docs): guided flows asked for in plain words, written by the agent | Not checked | No (ran) | Yes, grounded flows |
| 4. What talks to what? | No (ran: the map file has no edges) | Partly (docs): web requests matched to endpoints for many frameworks; no call graph described | Not checked | Partly (ran): file-level import edges from the experimental dependency parser, a 2D dependency view with cycle badges, and temporal coupling from git. No calls | Yes, with stated confidence |
| 5. What breaks if I change this? | No (ran) | Not described (docs) | Not checked | Partly (ran): incoming import edges and coupled files are visible; no impact query was found | Yes |
| 6. What can go wrong here, and is it handled? | No (docs) | Partly (docs): a security health check (keys in code, open database rules, unauthenticated endpoints) | Not checked | Partly (ran): code-smell metrics such as long methods and complexity. Nothing about errors or handling | Yes, failure paths |
| 7. Where should I start reading? | No (docs) | Yes (docs): a one-minute "Start here" tour | Not checked | No (ran) | Yes, tours |
| 8. What changed, and is the change risky? | Partly (ran and docs): what an agent read and edited in one session, with an error and churn strip. No git history | Partly (docs): a "Recent work" board | Not checked | Partly (ran): commits, fixes, age and renames per file from git. Comparing two maps was not checked | Yes |
| 9. Who knows this code? | No (ran: no authors in the map) | Not described (docs) | Not checked | Partly (ran): number of authors per file; `--author-ownership` blames every file (help text) | Yes |
| Scale ceiling | 10,000 files by design (ran). linux is shown as a partial map | Not stated (docs) | Not checked | linux drawn as the 67,954 of 96,080 files it parses (ran). The import parser ran out of memory on linux, even with a 12 GB heap (ran). Git parse 19.5 min on a single commit (ran) | 1,000,000 files at 60 fps (gate) |
| Same map for the same tree | Yes (ran) | Not checked; the agent names the parts, so a second run may differ | Not checked; SDD 25.1 says one map per question | Not measured byte for byte; same picture for the same file (ran) | Yes, byte-identical lock file |
| Stable geography as code changes | No (ran): every django file moved within 100 commits | Not checked | Not checked | Mostly at district level, with local reshuffles (ran, image comparison only) | Yes, fewer than 2 % of plots move per 100 commits |
| Works offline | Yes for map and replay (docs: "fully local"; nothing contacted during the runs was seen, but the network was not cut). The session judge calls the user's own agent CLI | The finished map works offline (docs). Building it and the Ask bar need Claude Code or Codex and an account | No: hosted | Yes (ran from local static files; README: no upload, no telemetry) | Yes |
| Runs project code | No (docs; reads the file tree and `git ls-files`) | Its scripts parse; the agent reads the code. Running project code is not described (docs) | Not checked | No (docs: static parsers) | No |
| Licence | MIT | MIT | Proprietary, hosted | BSD-3-Clause | Apache-2.0 |

## Where each falls short

**Mindwalk**
- The map is not a lasting place (ran). The same tree gives the same map, but every django file moved within 100 commits, and one in ten moved by about half the map's width. A replay of last week's session lands on a different city than today's.
- It stops at 10,000 files (ran). On linux the map becomes a breadth-first sample without saying what was dropped: almost all of `arch/` and `net/` disappear. The page says "partial map" but not what was dropped.
- No connections (ran). The map file holds files and folders with lines and bytes only: no imports, calls, flows, errors or authors. Of the nine questions it answers part of 1 and part of 8.
- Agent-centric: the map is the backdrop for a session log, not a way to read the code.

**Floorplan** (docs only)
- The map is made by a coding agent: it needs Claude Code or Codex and an account to build, update or ask. Cost, time and whether two runs agree were not checked.
- Aimed at people who do not read code. What it shows about real calls is limited to matching web requests to endpoints, as described.
- No size limits are stated. Whether it copes with django or linux is the main thing to learn from Jon's run.

**Codemaps** (not checked)
- Nothing could be verified from this container. SDD 25.1's description (one generated map per question, may go stale or misread a relationship, private repositories go through a hosted service) stands until Jon's run.

**CodeCharta**
- It shows metrics, not behaviour (ran). There are no flows, no failure paths and no explanation of what a part does.
- Scale costs time and memory outside the viewer (ran). On linux the source parse took 3.6 min, the git parse 19.5 min on a single commit, and the import parser ran out of memory even with a 12 GB heap.
- Its connections are file-level imports in a separate 2D view, marked experimental (ran). They are not drawn on the city by default, and their confidence is not stated.
- It skips what it cannot parse (ran): on django, 3,680 of 7,089 files, including templates and docs, are not on the map.
- The analysis needs Java 22 or newer (ran: it refuses Java 21), which is a real hurdle on a developer laptop.

## What each does better than the current Atlas design

**Mindwalk**
- Agent replay is fully built: a timeline with read, search and edit marks, subagent launches and context compactions, and an error and churn strip (docs). Atlas's agent view (SDD 25.3: "live and part of a deeper map") has to match this before it adds anything.
- It reads Claude Code, Codex and pi logs from their default folders without any setup (docs; seen once in the accidental run above). Atlas should read the same folders.
- It is honest when it gives up: an explicit `truncated` flag and a "partial map" label (ran). Atlas's merged blocks and instance cap should be just as visible to the user.
- It is fast and small: the July build mapped all 96,080 linux files in 3.1 s and 150 MB (ran); v0.5.0 builds its 10,000-file partial map in 0.8 s and 32 MB (ran).

**Floorplan** (docs only)
- It speaks plain language: named parts, a one-minute start tour, flows asked for in words, endpoints per part. For the "solo builder" of SDD 3 this may land better than any metric.
- Its health check targets concrete, common mistakes (keys in code, open database rules, unauthenticated endpoints), not abstract complexity.
- It never touches git: its output folder ignores itself (docs). Atlas's `.atlas/` folder, by contrast, is meant to be committed so a team shares one map (SDD 15.1).

**Codemaps** (not checked)
- From SDD 25.1 only: a question goes straight to a small map whose nodes jump to exact code. Atlas answers on one large map; whether that is faster to read for a single question is the open point.

**CodeCharta**
- Its metrics are broad and come with an open file format: about 20 code metrics, about 17 git metrics, temporal coupling and import edges, all mergeable into one `.cc.json` (ran). Some of these, such as the fix-commit ratio and temporal coupling, are worth checking against the lens list in SDD 4.
- The dependency view marks cycles with badges (ran). That is a cheap, readable answer to question 4.
- It shows the 67,954 linux files it parses in a browser on software rendering (ran), where Mindwalk now stops at 10,000 files.
- Mature and boring in a good way: BSD licence, published packages, a stable command line and an offline web viewer.

## Not reviewed

Found by chance, not opened beyond the npm registry entry:
- `@hybridlabor-api/bdb-synapse` 1.2.2 (npm, 2026-10-06), described as "3D Codebase Visualizer & Agent Session Replay Engine".

## Proposed replacement text for SDD 25.1 and 25.3

**Proposal for Jon.** Not applied to `docs/SDD.md`. The orchestrator applies whatever is accepted. Rows for Code City, CppDepend, Celesketch and the hosted sites are unchanged and not repeated here.

### 25.1, the four rows

| Tool | What it is | Overlap with Atlas | Gap, from a run on the test repositories |
| --- | --- | --- | --- |
| [Mindwalk](https://github.com/cosmtrek/mindwalk) | MIT, local Go binary (v0.5.0, August 2026). Draws a repository as a radial tree or treemap and replays Claude Code, Codex and pi sessions on it | Map of the file tree, height by lines, agent replay with a timeline, subagents and an error strip | Files and folders only: no imports, calls, flows or authors. The layout re-flows: every django file moved within 100 commits. The map stops at 10,000 files, so linux is a partial sample |
| [Floorplan](https://github.com/haydenschmitty/floorplan) | MIT plugin for Claude Code and Codex (0.11.0). Scripts parse the code and the agent names the parts | Zoom levels down to endpoints, flows, a start-here tour, an Ask bar, a security health check | Needs a coding agent and an account to build and update the map. Aimed at people who do not read code. Not yet run on the test repositories (Jon's run sheet) |
| [Codemaps](https://www.therundown.ai/tools/codemaps) | Cognition's question-driven, source-linked maps inside DeepWiki and Devin Desktop | Ask a question, get a map whose nodes jump to exact code | One generated map per question. It can go stale or misread a relationship. Private repos go through a hosted service. Not yet run on the test repositories (Jon's run sheet) |
| [CodeCharta](https://github.com/MaibornWolff/codecharta) | BSD-3-Clause metrics city from MaibornWolff (analysis 2.4, viewer 2.11) | Files as buildings, folders as districts, code and git metrics as area, height and colour, an experimental import graph with cycle badges | Metrics only: no flows, failure paths or explanations. Imports are file-level and in a separate 2D view. On linux, parsing takes minutes, the git parse took 19.5 minutes, and the import parser ran out of memory |

### Sources, proposed additions

- [Mindwalk repository](https://github.com/cosmtrek/mindwalk), replacing the Better Stack write-up as the source for Mindwalk.
- [CodeCharta repository](https://github.com/MaibornWolff/codecharta), so that row no longer rests on search results only.
- `docs/research/competitors.md`, for the runs on the test repositories.

### 25.3, replacement bullets

- A code city, and AI answers shown on a map, are no longer enough to stand out.
- Agent-session replay on a map already exists in Mindwalk and is polished: timeline, subagents, errors, edits. Atlas's agent view has to be live and sit on a map with connections, or it adds nothing.
- Stable geography is real ground. Run on django, Mindwalk moved every file within 100 commits, and CodeCharta kept its districts but reshuffled inside them. Neither has a lock file or any promise about places.
- Scale is real ground. Mindwalk stops at 10,000 files. CodeCharta draws the 67,954 linux files it parses but needs minutes of parsing, and its import parser ran out of memory there.
- Connections are partly taken. CodeCharta now shows file-level import edges and cycles in a separate view. Nobody reviewed shows calls with stated confidence, flows grounded in code, or failure paths.
- Plain-language parts, tours and health checks exist in Floorplan, written by a coding agent. Atlas's computed, local version has to be as easy to read.
- The ground no reviewed tool holds together is unchanged: a computed map with stable, shared geography; native speed at very large scale; connections with stated confidence; grounded flows; failure paths; and all of it local, with no project code run.
- Mindwalk and CodeCharta were run on ripgrep, excalidraw, django and linux on 2026-12-11 (`docs/research/competitors.md`). Floorplan and Codemaps need an account and are known from their own pages until Jon's runs are added.
- The review was a web search and four tools on one day. Something closer may exist that it did not find.

## What waits for Jon

See `competitors/run-sheet-jon.md`: Codemaps with an account, Floorplan with a coding agent, Mindwalk's replay of a real session on a test repository, and how each looks and feels on the Mac. His answers are added to this report in a follow-up commit by the orchestrator.
