# 0037: M2 back-end work starts before the M1 gate

Date: 2026-12-13. Decided by Jon.

## Context

The rest of M1 is a chain of interface stories (inspector, Code tab, editing, docked layout) and a findability test that needs five developers. About half of M2 is back-end work in crates that chain does not touch.

## Decision

Jon: "Yes, go ahead and write the stories and start those sessions on the work when you're done."

The orchestrator writes the M2 back-end stories and starts them now, before the M1 gate:

- reference extraction and the name-to-referrers index;
- the resolver;
- SCIP import and the accuracy harness;
- graph queries (reach, blast radius, paths, cycles, unused code);
- Git history import;
- the full-text search index.

Not started until M1 is finished: anything drawn on the map or shown in the web layer (ribbons, bundling, focus, tool panels, search interface, lens panels).

## Rules while both run

- M1 work has merge priority.
- M2 back-end stories do not edit `crates/atlas-app`, `ui/`, `crates/atlas-render`, `crates/atlas-scene` or `crates/atlas-layout`.
- The M1 gate is still judged on its own, and Jon's go is still needed for the rest of M2.
