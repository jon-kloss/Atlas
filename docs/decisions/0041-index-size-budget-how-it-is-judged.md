# 0041: Index-on-disk budget: the parse cache does not count, and the 15% applies from 100 MB of source

Date: 2026-12-13. Decided by Jon.

## Context

SDD 19 says "Index on disk: under 15% of the source size" and defines neither "index" nor "source". Spike #376 (`docs/research/index-size.md`) measured the index with links and the text index on: ripgrep 118.6%, tokio 182.1%, django 108.9%, excalidraw 12.8%, linux 7.2% of source (cloud container). Excalidraw passes because 89% of its bytes are not code; linux because C has no symbols yet (estimate about 45% once it has). M0 never measured this row. The shrink story (#385, no feature lost) brings the first three to about 58 to 100%, or 46 to 72% with the parse cache left out. Nothing short of dropping links or the text index reaches 15% on small, code-dense repositories.

## Decision

Jon: "I accept both recommendations".

1. **The parse cache does not count toward the budget.** It can be deleted and rebuilt. Its size is reported separately.
2. **The 15% applies to repositories of 100 MB of source or more**, judged on the pinned linux checkout once C symbols and links exist. **Below 100 MB of source the budget is an absolute ceiling of 100 MB of index.**

"Source" stays what the tools count today: the bytes of every file the walk keeps after ignore rules.

## What this does not decide

- If the linux checkout misses 15% once C symbols and links exist (the spike's estimate is about 45%), the budget comes back to Jon. This decision does not raise it.
- Whether the parse cache moves to its own file (package G of the spike). #385 keeps it in the store, compressed.

## Consequences

- #385 runs as filed and reports index size with the parse cache shown separately.
- The M2 back-end report (#317) judges index size by this rule and prints both figures.
- SDD wording owed by the orchestrator: section 19, the "Index on disk" row.
- Decision 0029 (the 15% includes the full-text index) still holds.
