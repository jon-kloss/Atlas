# 0043: The M2 interface work starts before the M1 gate

Date: 2026-12-14. Decided by Jon.

## Context

Decision 0037 let the M2 back end start before the M1 gate and held the interface half (anything drawn on the map or shown in the web layer) until the gate and Jon's go. Decisions 0038 and 0040 held the highlight set and the teaching interface the same way. By 2026-12-14 every M2 back-end story and its follow-ups were merged, and the M1 gate waited only on Jon's one findability session (decision 0042), which Jon could not finish that day. With nothing else to build, the orchestrator asked whether to start the M2 interface stories before the gate is judged.

## Decision

Jon: "Yes, start on them".

1. The orchestrator plans and starts the M2 interface stories now: wiring links into the app, connections on the map, tools and panels, the search interface, the Git lenses and remaining lenses, and the stories held by decisions 0038 and 0040 (#348, #367, #368).
2. The rule of decision 0037 that M2 sessions do not edit `crates/atlas-app`, `ui/`, `crates/atlas-render`, `crates/atlas-scene` or `crates/atlas-layout` ends. Stories that edit `crates/atlas-app/src/shell.rs` still run one at a time.

## What this does not decide

- **The M1 gate is still judged on its own.** It still needs Jon's findability session and his go. M2 interface work merging first does not pass it.
- Fixes that come out of Jon's Mac testing (bugs, and his notes on what needs iteration) have merge priority over M2 interface stories.
- The M2 gate is unchanged (SDD 23.1; question 47 on which accuracy targets stand is still open).

## Consequences

- The findability session is run on whatever `main` is that day; the interface will have moved since the kit was written. The session sheet's targets do not depend on M2 features, and search must not be used in it (the protocol already says so).
- The plan for the interface half is `docs/plan/m2-interface.md`.
