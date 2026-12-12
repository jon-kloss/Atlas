# Layout rules for change: annex and hold, and what the stability gate counts

Date: 2026-12-12
Decided by: Jon
Status: accepted

## Context

SDD 4.3 rule 4, built as written (#91), fails the M1 stability gate (SDD 20: fewer than 2% of plots moved in any stretch of 100 commits). Measured in #94 and again in spike #178 (`docs/research/layout-stability.md`; Linux container; real histories are an approximate mapping): worst window over the last 500 commits with the SDD rules: synthetic 11.35%, tokio 81.1%, django 63.0%, excalidraw 79.1%. Pushing neighbours south, growing the parent first and more survey slack alone all fail. An overflow annex with a held footprint gives synthetic 0.09%, tokio 0.00%, django 0.00%. Excalidraw stays at 72.3% under every rule because one commit in its history moves 509 files to other directories; without moves the history itself makes, it is 0.00%.

The orchestrator put three decisions to Jon (QUESTIONS 33). Jon, 2026-12-12: "yes to all three".

## Decision

1. **SDD 4.3 rule 4 becomes the annex rule.** A container that cannot grow south in place keeps its place and gains an annex: a second rectangle placed in its parent by rule 1, with room for the new plot and at least a quarter of the container's area. A parent with no room follows the same rule. An annex is drawn as part of its container and goes when it is empty.
2. **SDD 4.3 rule 3 becomes hold.** A file that changes bucket and cannot grow in place keeps its plot and its old footprint until it can grow in place or the next re-survey.
3. **The M1 stability gate (SDD 20 and 23.3) does not count files the commits themselves move to another directory.**

With these go, as proposed in the report: the lock file records one line per annex, and the re-survey offer gains two triggers (annexes; buildings drawn smaller than their size).

## Known costs, accepted

- A module or district can be drawn as several plates. An annex can land far from its container, at the city's east edge, when the parent is full.
- Some buildings are drawn one size too small until a re-survey (session-measured after 2,000 commits: tokio 23% of files, excalidraw 10%, django 2%).
- Nobody has seen annexes or held footprints on screen. If annexes look bad once drawn, the fallback is "annex with cheap moves" (candidate E in the report), which comes back to Jon.
- The annex size (a quarter of the container's area) and the two new re-survey thresholds are first guesses, not tuned.

## What follows

- `docs/SDD.md` 4.3 (rules 3 and 4, lock file, re-survey), the M1 gate row in 20 and the stability row in 23.3 are changed with this record.
- A new story makes annex and hold the default rules in `atlas-layout` and moves the gate metric's exclusion into the replay engine. #89 (lock file) waits for it, and #92, #93, #95, #96 follow as before.
- A follow-up after #100 shows in the scene that an annex belongs to its container.
