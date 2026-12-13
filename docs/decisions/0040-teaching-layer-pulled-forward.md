# 0040: The teaching layer is pulled forward: short briefing, no-AI first tour, first-view rule, teaching tasks

Date: 2026-12-13. Decided by Jon.

## Context

Research spike #354 (`docs/research/teaching-big-picture.md`) found that the SDD builds everything that teaches last (briefing, tours and reading order in M4), and put six questions to Jon, each with a recommendation of yes. Decision 0039 had already set the principle that teaching runs through every feature.

## Decision

Jon: "I will leave answering those questions up to you and I will agree with your recommendation". The orchestrator's recommendation was yes to all six:

1. **A short computed briefing at the end of M2.** Three lines first (what this is, its parts, its front door); the other rows folded one click away. Computed, no AI.
2. **A deterministic "Show me around" tour** with six stops: the city, the front door, one path through, the heart, the outside world, where next. It exists with AI off; AI only rewords it.
3. **A first-view rule in the SDD.** On first open, Systems level shows district names with purpose lines, landmarks, highways, docks and beacons. Risk markers, cycles, lens numbers and floors wait until the user changes lens or zoom. A default, not a mode.
4. **Teaching tasks in the test kit** (explain, front door, where to change, predict, recall), recorded from the end of M2. No pass rule yet: it is set after the first five results, and the gate is at M6.
5. **Coach marks at first contact** instead of four at first open (SDD 17.6).
6. **The repository's own architecture documents** (ARCHITECTURE.md, docs folders, ADRs) are linked from the briefing, and a district's purpose line comes from its manifest description or README.

## What this does not decide

- The M1 gate is unchanged and still judged on its own. The interface parts wait for the M1 gate and Jon's go for the M2 interface half (decision 0037).
- Not decided: a Plain view (the first-view rule may make it unnecessary; revisit after the teaching tasks have results), learning fog by district, pattern search, AI-proposed search words.
- The research's evidence is partly from search snippets; the teaching tasks (4) are the check on whether this works.

## Consequences

- Stories: #365 teaching tasks in the kit (starts now, documents and `atlas-bench` only), #366 briefing and tour data back end (M2 back end under decision 0037, after #301), #367 first open: briefing, first-view rule and tour (M2 interface half, after the M1 gate, with #348), #368 feature introductions at first contact and the three-level review of merged features (M2 interface half).
- SDD wording owed by the orchestrator: 11.1 (short form of the briefing), 11.2 (the deterministic tour), 17.6 (first-view rule, coach marks at first contact), 23.1 (milestone order: briefing and first tour move from M4 to the end of M2).
- This adds interface work to M2. Its size has not been estimated; the M2 plan is revised when the M1 gate is judged.
