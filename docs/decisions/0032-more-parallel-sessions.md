# More story sessions in parallel

Date: 2026-12-12
Decided by: Jon
Status: accepted

## Context

`HANDOFF.md` told the orchestrator to start with at most three implementation sessions at once. On 2026-12-12 six M1 stories were ready while three lanes were full. Jon: "are we able to get some more work done in parallel?" and "i feel like we are moving rather slowly with implementation and if possible i would like to move more work through that can be in parallel".

## Decision

- There is no fixed cap on story sessions. Every ready story whose blockers are merged is started, longest chain first.
- Kept: two stories share an area only when both are `parallel-safe` or they touch different parts of it, and each is told what the other edits; stories that rewrite the same module wait for each other; stories that edit `crates/atlas-app/src/shell.rs` run one at a time.
- Bugs in different crates may be fixed at the same time, each in its own fresh session.
- Unchanged: the orchestrator reviews and merges every pull request; CI must be green on every job; a test session runs per batch of about five merges.

## What follows

- Expect more merge conflicts in shared files (`Cargo.toml`, `Cargo.lock`, `map.rs`, scene arrays). Sessions merge `main` into their branch; they never rebase or force-push. The merge-keeper session (decision 0018) is turned back on if conflicts start to hold pull requests up.
- The limit is now the orchestrator's review, not the number of lanes. If reviews queue up, that is reported to Jon.
