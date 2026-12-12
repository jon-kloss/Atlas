# Layout stability: candidate rules measured against the 2% budget (spike #178)

For Jon's decision on QUESTIONS item 33. Written by the #178 spike session on 2026-12-12. Nothing in the SDD or in the default behaviour on `main` changes with this spike.

## The answer in short

- **SDD 4.3 as written cannot meet the M1 gate**, and changing rule 4 alone is not enough on real histories. Two separate things move plots: rule 4 relocating a full container (the large moves #94 found), and rule 3 moving a file that grows a bucket and cannot grow in place (small, but steady, and alone enough to break 2% in a repository of 800 files).
- **Recommended: rule 4 "annex" (candidate C) plus rule 3 "hold"**. A full container that cannot grow in place keeps its place and gets a second rectangle (an annex) beside it; a file that cannot grow in place keeps its plot and its old footprint until it can grow or the next re-survey. Nothing already placed ever moves. Measured worst 100-commit window, last 500 commits: synthetic 0.09%, tokio 0.00%, django 0.00%, excalidraw 0.00% once moves the history itself makes are left out (72% with them, see the next point). Wasted area stays near its starting level (excalidraw, which grows fastest, goes from 37% to 62% over 2,000 commits) instead of climbing to 62% to 86%.
- **The gate metric needs one decision too.** excalidraw's history moves 509 files to other directories in one commit (a real refactor). The #94 metric counts those as layout moves, so excalidraw fails under every rule, including one that moves nothing on its own. I propose the gate counts only moves the layout makes: files the commits move to another directory are left out.
- **The costs of the recommendation**: a module or district can be drawn as two or more plates (annexes), and an annex lands far from its container when the parent has no room (the city then grows east); footprints lag: after 2,000 commits, 23% of tokio's files (199) are drawn at a smaller size than their line count says, 10% of excalidraw's, 2% of django's. Both are cleared by a re-survey, so I propose two new re-survey triggers. The lock file needs a record per annex.
- **Not recommended**: A (push neighbours south) still moves 47% to 80% (more than rule 4 on the synthetic history); B (grow the parent first, move the cheaper side) helps but still fails (11% to 77%); more survey slack alone gets django under 2% at 1.5 but not tokio or excalidraw, and starts every city 66% to 68% empty instead of 41% to 49%; the rule 3 "nudge" variant almost never finds room and changes nothing measurable.

## How this was measured

Machine for every number: a Linux cloud container, 4 vCPU Intel Xeon @ 2.10 GHz, 15 GB memory, release build. Not one of Jon's machines. Replay results do not depend on the machine (integer arithmetic, deterministic); only the timings do.

**Metric.** The #94 metric, unchanged (`crates/atlas-layout/src/replay.rs`): a window of 100 commits runs from commit `i` to `i + 100`; a file is moved when it is present at both ends and its column or row differ; the share is moved files over plots at the window start; the gate needs every window under 2%. "Windows >= 2%" counts failing windows out of all windows (401 for 500 commits). Wasted area is free cells of every container over the city rectangle.

The spike's example also splits each moved file by cause, per window: moved to another directory by the history (a rename or move to another module, or into a new module), carried by a container that moved, or a bucket change (rule 3). The column "without directory moves" leaves out the first kind. This split is done by the example (`crates/atlas-layout/examples/replay_rules.rs`), not by `Replay`; its first column is checked against `Replay`'s own worst window on every run.

**Histories.**

- Synthetic: the seeded generator of #94 (20,000 files, 12 files per module, 20 modules per district), seeds 1 to 5, 500 and 2,000 commits.
- Real: tokio (tokio-1.54.1), django (6.1.4), excalidraw (v0.18.1) at the pins of `docs/plan/test-repos.md`, fetched with `atlas-testrepos fetch --history 4000`. The last 500 and the last 2,000 first-parent commits before each pin are replayed from the tree just before them. `docs/research/layout-stability/git_history.py` turns them into a text history; the example reads it.

**How a repository becomes a tree (approximate).** Districts are top-level folders (files at the root form a district "(root)"); every district has role Library. Modules are the directories that hold files, flattened under their district (`src/a/b/x.rs` is in module `src/a/b` of district `src`). Every blob is a file (submodules skipped). Text files are measured in non-blank lines, comments included (SDD 4.1 leaves comments out); files with a NUL byte in their first 8,000 bytes in bytes. First commit is the first-parent commit that added the path, following renames, within the fetched history; older files get the oldest fetched commit's time and fall back to path order. Each first-parent commit is one batch: its diff against its first parent with git's default rename detection (50%). A module that loses its last file goes; so does a district. This is not the walker, parser or unit detection Atlas will use (#96), so the real-history numbers are approximate. The size of the differences between candidates is far larger than anything this approximation could change.

**Reproduce.** `docs/research/layout-stability/run.sh` (steps in its header); the raw tables are in `docs/research/layout-stability/results/`. One combination:

```
cargo run --release -p atlas-layout --example replay_rules -- --history tokio-500.txt --rules annex --rule3 hold --twice
```

`--twice` replays every combination twice and stops if the reports differ; every 500-commit row below was run with it. The annex numbers were re-measured after the code review fixed an annex that a measure change emptied but never removed, and an annex size rounded down; gate shares did not change, annex counts and wasted area moved slightly.

**Reproducing #94.** With the SDD rules the example gives the #94 numbers: synthetic seed 1 11.35% (2,274 / 20,036), 401 of 401 windows, 73 containers relocated, wasted 45.3% to 54.4% (identical to #94); tokio 81.1% (#94: 78.6%), django 63.0% (63.0%), excalidraw 79.1% (79.1%). The tokio difference comes from the history script (the #94 driver was not committed); the conclusion is the same.

## The candidates

All candidates sit behind `LiveLayout::set_growth` (`atlas_layout::Growth`) and `LiveLayout::set_rule3` (`atlas_layout::Rule3`), in `crates/atlas-layout/src/growth.rs`. The default is the SDD: `Growth::Sdd` and `Rule3::Sdd`.

Rule 4, a container with no room. Every candidate first looks in every rectangle of the container, grows it in place when the strip south (and east if needed) is free, and lets the city grow as rule 4 does. They differ when the container cannot grow in place:

| | Rule | What happens |
| --- | --- | --- |
| SDD | rule 4 as written | The container moves within its parent by rule 1, at its new size, carrying everything in it; if the parent has no room, the parent grows or moves the same way |
| A | push neighbours | The container grows south in place. Every sibling its new rectangle overlaps shifts south just enough to clear it, and so on down the parent; the parent grows the same way if they no longer fit, up to the city, which grows south |
| B | grow the parent first | If the new rectangle runs past the parent's edge, the parent grows first. Then the cheaper move is made, counted in plots carried: move the container by rule 1 (as the SDD), or move the siblings that block its new rectangle by rule 1 and grow in place. If the parent has no room for the move, it grows by the same rule and the choice is made again |
| C | annex | The container keeps its place and gets an annex: a second rectangle placed by rule 1 in its parent, anchored on the container, with an inner side of the larger of what the child needs and the square root of a quarter of the container's inner area. A parent with no room for the annex follows the same rule. Nothing already placed moves |
| D | more slack | Survey slack 1.25 or 1.5 instead of 1.12 (step 2), also for containers added later; rule 4 unchanged, and combined with the others |
| E | annex with cheap moves (my own) | As C, but before making an annex, make B's cheaper move when it carries at most 1 in 1,000 plots (at least one) and fits without growing the parent. Idea: spend a small, bounded part of the budget to keep containers in one piece |

Rule 3, a file that grows a bucket and cannot grow in place (both variants are my own, found when C still failed tokio):

| | Rule | What happens |
| --- | --- | --- |
| SDD | rule 3 as written | It moves by rule 1 |
| nudge | grow over the old plot | It first takes the nearest larger square that covers its old plot (its corner moves west or north by at most the growth), then rule 1 |
| hold | keep the plot | It keeps its plot and its old bucket; its footprint lags its size until a later change lets it grow in place, or the next re-survey |

## Results

### Worst 100-commit window, last 500 commits, slack 1.12

"gate" is the #94 metric; "layout" leaves out files the history moved to another directory. Synthetic is seed 1; seeds 2 to 5 are in the next table.

| Rule 4 | Rule 3 | synthetic gate | tokio gate | django gate | excalidraw gate | excalidraw layout |
| --- | --- | --- | --- | --- | --- | --- |
| SDD | SDD | 11.35% (401) | 81.12% (401) | 63.03% (186) | 79.06% (401) | 72.67% (401) |
| A push | SDD | 49.97% (401) | 58.06% (401) | 47.01% (401) | 79.80% (401) | 45.67% (401) |
| B parent first | SDD | 12.12% (401) | 30.15% (401) | 11.00% (100) | 76.98% (401) | 18.65% (382) |
| C annex | SDD | **0.11%** (0) | 3.46% (126) | **0.24%** (0) | 72.32% (378) | 2.39% (69) |
| E annex + cheap moves | SDD | **0.24%** (0) | 3.57% (126) | **0.55%** (0) | 72.32% (378) | 2.39% (69) |
| SDD | hold | 11.26% (401) | 78.62% (401) | **0.24%** (0) | 78.79% (378) | 71.93% (373) |
| B parent first | hold | 11.93% (401) | 12.00% (217) | **0.13%** (0) | 76.98% (401) | 11.79% (369) |
| C annex | hold | **0.09%** (0) | **0.00%** (0) | **0.00%** (0) | 72.32% (167) | **0.00%** (0) |
| E annex + cheap moves | hold | **0.14%** (0) | **0.12%** (0) | **0.06%** (0) | 72.32% (178) | **0.15%** (0) |

In brackets: windows at or over 2%, of 401. Bold: under 2% in every window. The synthetic "layout" share is 0.03% for C, 0.00% for C + hold. tokio and django have no directory moves in these 500 commits, so their layout share equals the gate share. The nudge variant gives the same numbers as SDD rule 3 in every row above (it found a covering square in only a handful of changes across all runs); it is in the raw tables.

Synthetic seeds 2 to 5 (gate share, 401 windows each): SDD 10.27% to 13.59% (356 to 396 windows over); C 0.08% to 0.10% (0 over); E 0.30% to 0.45% (0 over); C + hold 0.04% to 0.09% (0 over), layout share 0.00%.

### More survey slack (D)

Gate share, last 500 commits, rule 3 as the SDD unless named:

| Rule 4 | Slack | synthetic | tokio | django | excalidraw (layout) | Wasted at start |
| --- | --- | --- | --- | --- | --- | --- |
| SDD | 1.12 | 11.35% | 81.12% | 63.03% | 72.67% | 41% to 49% |
| SDD | 1.25 | 9.56% | 75.63% | 11.07% | 72.07% | 50% to 58% |
| SDD | 1.50 | 3.60% | 74.77% | **0.68%** | 71.53% | 66% to 68% |
| B | 1.50 | 5.15% | 4.59% | **0.67%** | 13.31% | 66% to 68% |
| C | 1.50 | **0.11%** | 3.23% | **0.21%** | 2.39% | 66% to 68% |
| C + hold | 1.25 | **0.09%** | **0.00%** | **0.00%** | **0.00%** | 50% to 58% |
| C + hold | 1.50 | **0.09%** | **0.00%** | **0.00%** | **0.00%** | 66% to 68% |

Wasted area at start is that of the four 500-commit starting trees. Slack helps rule 4 only where most moves come from small containers filling (django); it does nothing for tokio and excalidraw, whose large districts outgrow any reasonable slack within 500 commits, and it costs a much emptier city from the first survey. With C + hold it is not needed.

### Wasted area and city size, last 2,000 commits, slack 1.12

SDD 24 asks for wasted area over 2,000 commits. Start, end and maximum; city extent in cells (east-west by north-south) at start and end.

| Rule 4 + rule 3 | synthetic | tokio | django | excalidraw |
| --- | --- | --- | --- | --- |
| SDD | 45% / 62% / 63%; 839x780 to 1309x780 | 40% / 86% / 87%; 148x138 to 460x308 | 47% / 70% / 71%; 517x417 to 946x417 | 37% / 79% / 86%; 100x95 to 305x343 |
| A push | 45% / 66% / 66%; to 839x1337 | 40% / 56% / 57%; to 149x295 | 47% / 50% / 50%; to 517x465 | 37% / 78% / 80%; to 239x402 |
| B parent first | 45% / 63% / 64%; to 862x1201 | 40% / 58% / 61%; to 149x308 | 47% / 55% / 56%; to 640x417 | 37% / 67% / 78%; to 239x276 |
| C annex | 45% / 43% / 45%; to 872x780 | 40% / 44% / 53%; to 301x138 | 47% / 44% / 47%; unchanged | 37% / 62% / 76%; to 478x131 |
| E | 45% / 43% / 45%; to 882x780 | 40% / 45% / 53%; to 301x138 | 47% / 44% / 47%; unchanged | 37% / 59% / 74%; to 432x131 |
| C + hold | 45% / 43% / 45%; to 872x780 | 40% / 42% / 52%; to 227x138 | 47% / 45% / 47%; unchanged | 37% / 62% / 71%; to 449x129 |

Over 2,000 commits C + hold keeps the layout share at 0.00% on all four histories (1,901 windows each). The gate share is 0.18% synthetic, 3.41% tokio, 0.01% django and 72.3% excalidraw, all from directory moves in the histories.

Annexes made (and still holding files at the end), 2,000 commits, slack 1.12: C: synthetic 268 (262), tokio 158 (140), django 102 (96), excalidraw 178 (78). C + hold: 254 (249), 70 (66), 31 (27), 118 (55). For scale, the synthetic city has about 1,700 modules.

### Held footprints (rule 3 hold)

Files whose drawn bucket is smaller than their size says, at the end of the replay, C + hold:

| History | 500 commits | 2,000 commits |
| --- | --- | --- |
| synthetic | 13 of about 20,300 | 59 of about 20,400 |
| tokio | 71 of about 870 (8%) | 199 of about 870 (23%) |
| django | 59 of about 7,030 (0.8%) | 141 of about 6,900 (2%) |
| excalidraw | 47 of about 700 (7%) | 71 of about 700 (10%) |

This is the price of hold. A held file is usually one bucket behind (the bucket boundaries double), but this was not measured.

### Time per change at 1,000,000 files

`cargo run --release -p atlas-layout --example live_change -- --growth <rule>` (1,000,000 files, 20,000 single changes, then 20 batches of 1,000). Same machine. Microseconds.

| Rule 4 | single change median | p99 | max | changes that moved a container: median / max | batch of 1,000: median / max |
| --- | --- | --- | --- | --- | --- |
| SDD | 4.97 | 1,119 | 2,956 | 84 / 2,956 (2,338 changes) | 25,636 / 36,523 |
| A push | 5.34 | 9,541 | 74,984 | 129 / 74,984 (2,317) | 244,400 / 352,182 |
| B parent first | 4.92 | 1,211 | 3,777 | 106 / 3,777 (2,324) | 21,817 / 31,097 |
| C annex | 4.49 | 117 | 251 | none moved | 14,913 / 17,558 |
| E annex + cheap moves | 4.74 | 225 | 726 | 101 / 724 (1,460) | 22,806 / 33,665 |

Rule 3 as the SDD in every row (the 1 ms single-change budget of #90 and the 50 ms batch budget of #91 refer to these). C has the best tail because nothing is carried: its p99 is about a tenth of the SDD's. A breaks both budgets (p99 9.5 ms, batches up to 352 ms). Raw output: `results/live_change.txt`.

## What each candidate would change

### A. Push neighbours

- **SDD 4.3 text.** Rule 4 becomes: "A container with no room grows south by whole rows, keeping its north-west corner. Siblings its new rectangle overlaps move south by just enough rows to clear it, and so on; the parent grows the same way when they no longer fit. The city can always grow."
- **Look.** No holes and the most compact city of all (wasted area 50% to 56% on django and tokio), but whole districts slide south, often several times in 100 commits, and the city becomes tall and narrow. The worst on the gate.
- **Lock and re-survey.** No format change. The 10% moved trigger would fire constantly.

### B. Grow the parent first

- **SDD 4.3 text.** Rule 4 becomes: "A container with no room grows south by whole rows. If that would cross its parent's edge, the parent grows first. If siblings are in the way, whichever is cheaper in plots moves within the parent by rule 1: the container at its new size, or the siblings in the way."
- **Look.** Like the SDD with fewer and smaller moves; holes still open where things left.
- **Lock and re-survey.** No format change. Still fails the gate: 11% to 77%.

### C. Overflow annex (recommended for rule 4)

- **SDD 4.3 text.** See the proposed wording below.
- **Look.** Nothing jumps. A module or district can be drawn as more than one plate. When the parent has room the annex sits next to its container (rule 1, anchored on it); when it does not, the parent itself gets an annex, and at city level the city grows east, so a district's annex can end up at the city's east edge, far from the district (tokio's city doubled east over 2,000 commits). The renderer would need to show that an annex belongs to its container: the same plate colour, one label, and perhaps a thin link. Holes appear only where files are deleted; wasted area stays near the survey's.
- **Lock file.** The lock records plots only. An annex's rectangle and owner must be recorded as well: one line per annex (annex id, container id, column, row, width, height). That is a lock format change, out of scope here (it belongs with the lock story, #92). Today `LiveLayout::from_layout` cannot rebuild a layout with annexes, because the tree has no annex nodes.
- **Re-survey.** With almost no moves, the 10% moved trigger will rarely fire. A re-survey folds annexes back into their containers, so I propose a trigger on them (below).

### D. More slack

- **SDD 4.3 text.** Step 2's factor 1.12 becomes 1.25 or 1.5 (and the 12% in the prose with it).
- **Look.** A visibly emptier city from the first survey (66% to 68% wasted at 1.5).
- **Lock and re-survey.** No format change; at 1.5 every container starts about a third empty, close to the 40% empty trigger (not measured per container). Not needed with C + hold.

### E. Annex with cheap moves

- **SDD 4.3 text.** As C, plus: "Before adding an annex, the container may instead move within its parent, or move the siblings in its way, when that moves at most one plot in a thousand."
- **Look.** Fewer annexes (django: 54 against 102 over 2,000 commits) for a small share of the budget (0.06% to 0.55% worst window). A reasonable variant if annexes turn out to look bad; it adds a parameter.

### Rule 3 hold (recommended for rule 3)

- **SDD 4.3 text.** See below.
- **Look.** No file jumps when it grows. Some buildings are drawn smaller than their size: up to 23% in tokio after 2,000 commits. Footprint already encodes size only in eight coarse buckets (SDD 4.1), so a lag of one bucket is a modest error, but it is an error.
- **Lock file.** No change: the lock already records each plot's bucket, which is the drawn one.
- **Re-survey.** A re-survey gives every file its true bucket. I propose a trigger on held footprints (below).

### Rule 3 nudge

Measured and dropped: the survey packs files north-west first, so the cells west and north of a file are almost never free. It changed nothing measurable.

## Proposed SDD wording

For Jon to accept, change or reject. Changes against SDD 4.3 and 20 as they are now.

**SDD 4.3, rules for change, rule 3:**

> 3. **A file that changes bucket** grows in place when the cells to its east and south are free, and always shrinks in place. Otherwise it keeps its plot and its old footprint until it can grow in place or the next re-survey.

**SDD 4.3, rules for change, rule 4:**

> 4. **A container with no room** grows south by whole rows when the cells south of it in its parent are free. Otherwise it keeps its place and gains an annex: a second rectangle, placed in its parent by rule 1 as if it were the next child after the container, with room for the new plot and at least a quarter of the container's area. A parent with no room for the annex follows the same rule. An annex is drawn as part of its container and goes when it is empty. The city can always grow.

**SDD 4.3, lock file:** add "Every annex is recorded as one line: annex id, container id, column, row, width, height."

**SDD 4.3, re-survey:** "Atlas offers a re-survey, with a before and after preview, when any container is more than 40% empty, when more than 10% of plots have moved since the last survey, when any container has more than one annex (or annexes make up more than 10% of the city's container area), or when more than 10% of buildings are drawn smaller than their size. It never re-surveys on its own." The thresholds are a first guess, not measured.

**SDD 20, M1 gate:** "Replaying 500 commits moves fewer than 2% of plots in any stretch of 100 commits, not counting files the commits themselves move to another directory." (Only if Jon agrees that a refactor that moves files is not instability; otherwise excalidraw cannot pass under any rule.)

**SDD 4.3, step 2:** unchanged (slack stays 1.12).

## Not verified, and what is approximate

- The real histories are approximate (the mapping above); they are not what #96 will produce. The synthetic generator is the #94 one, with its own assumptions.
- Nothing here was seen on screen. The look of annexes, long districts and held footprints is reasoned, not rendered.
- The lock file with annexes was not designed or tested; a layout with annexes cannot be reloaded by `LiveLayout::from_layout` today.
- Timings come from a Linux cloud container, not Jon's machines.
- The annex size (a quarter of the container's inner area), E's cap (1 in 1,000 plots) and the re-survey thresholds were picked once and not tuned.
- Held footprints: how far behind a held file is was not measured, only how many are behind.
- Region-level containers (more than 24 units) do not occur in these histories.

## Code on this branch

- `crates/atlas-layout/src/growth.rs`: `Growth`, `Rule3`, the candidates and their tests. Hooks in `live.rs` and `live_container.rs`: `find_pos` returns the rectangle it placed into (always the container itself under the SDD rules), the sweep keeps a container while an annex holds files, and new containers are sized with the replay's survey rules. `Replay::with_rules` starts a replay with given survey and growth rules.
- `crates/atlas-layout/examples/replay_rules.rs`: the measurement driver. `live_change` gained `--growth`.
- The default is unchanged and tested as such: every existing test passes unmodified; a new test replays three synthetic histories with `Replay::new` and with `Replay::with_rules(.., default slack, Growth::Sdd)` and checks every step, the report and the layout are equal; the `replay` example's output for seeds 1 to 5 and `live_change`'s counts (100,000 files) are byte-identical to `main`'s build.
- Every candidate is checked for the layout invariants (inside the parent, no overlap, occupancy consistent) after every commit of three synthetic histories, and for determinism; C + hold is checked to move only files the history moves to another container.

The orchestrator and Jon decide whether this code is merged; it changes no default.
