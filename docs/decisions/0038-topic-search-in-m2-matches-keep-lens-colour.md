# 0038: Topic search is built in M2; matches keep their lens colour and the rest dims

Date: 2026-12-13. Decided by Jon.

## Context

Jon asked for a really good search: type a variable name, a design pattern, or a plain word such as "API" or "database", and the map highlights everything related so the user can click into it. Research spike #340 (`docs/research/usability-ideas.md`) proposed topic search for plain words (section 4.3) and a reusable highlight set (section 5), and put ten questions to Jon (section 14). The orchestrator recommended: build topic search in M2 on the evidence that exists by then, and draw matches in their lens colour with everything else dimmed.

## Decision

Jon: "Build it in m2. And I agree with you match suggestion".

1. **Topic search is added to SDD 10 and built in M2**, not held for the M3 adapters. It is deterministic: a shipped topic table (data, like adapters) plus a project's own `.atlas/topics.toml`; evidence from file kinds, paths, names, identifier words, comments and package imports; every match says why it matched, grouped Strong, Likely, Mentioned. Later evidence (adapters in M3, the glossary in M4) is added as it lands. An AI model never decides what matches.
2. **Matches keep their lens colour; everything else dims.** Matches do not turn the accent colour.

## What this does not decide

The other questions in section 14 of the research document stay open: pattern search, sending query text to an AI model for extra words, a tour with no AI, a Plain view, the default search scope, and the name-index fallback at 1,000,000 files.

## Consequences

- A back-end story for the topic table and topic query starts as an M2 back-end story under decision 0037 (crates `atlas-graph` and `atlas-index` only), after the full-text index (#315) merges.
- The highlight set is drawn by the renderer, so it belongs to the M2 interface half: it waits for the M1 gate and Jon's go, as decision 0037 says. It is built first in that half, because search, the legend, blast radius and tours all use it.
- SDD 10 wording for topic search is owed by the orchestrator.
