# M1 starts; planning assumptions accepted; OFL-1.1 allowed for fonts

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

M1 was planned as 89 stories (issues #60 to #148). The orchestrator put ten questions to Jon (QUESTIONS 17 to 26), each with a working assumption, and asked for the go. Jon, 2026-12-11: "yes go for M1, OFL is fine, yes to all eleven" (the eleven are the research decisions, record 0029).

## Decision

- **M1 implementation starts.**
- **Fonts:** OFL-1.1 is accepted for bundled font files (IBM Plex, SDD 4.4). It is not accepted for code.
- The assumptions stated in QUESTIONS 18 to 26 are the working rules for M1:
  - CC0-1.0 is accepted; BSL-1.0 is not (`twox-hash` instead of `xxhash-rust`; `notify` pinned to a version that does not pull it).
  - A new desktop-only crate `atlas-index` holds the pipeline driver (adds to SDD 18.1).
  - Structure stays the default lens in M1 although height is flat until M2.
  - Ids are built as SDD 5.1 says; a shared layout file stops matching files renamed after sharing. A design answer is owed before shared layouts are relied on.
  - The first survey waits for the full history walk; the 2-second first-picture budget is reported, not promised, for the very first open.
  - Container rectangles are stored as extra lines in the lock file and in the store (adds to SDD 4.3 and 18.4).
  - `specta` and `tauri-specta` release candidates are pinned exactly; `ts-rs` is the fallback.
  - M1 gate: all five developers find all three things in 3D within 3 minutes each, 2D recorded for information; the 500-commit replay runs on `tokio`, `django` and `excalidraw` at their pins and all must pass; Jon recruits the five and sessions run on his Mac.
  - The competitor review (#119) runs alongside and does not block.
- The smaller gaps (QUESTION 27) use the assumption written in each story until Jon says otherwise.
