# M0 parse budget and repository

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 23.1 requires 'a 100,000-file repo parsed inside the budget'. The only 100,000-file budget in SDD 19 is the cold index (under 45 seconds), which covers the whole pipeline, while M0 only walks and parses. No test repository has exactly 100,000 files. C is otherwise an M3 language.

## Decision

- Repository: the pinned `linux` commit (decision 0007).
- Work measured: walk with ignore rules, content hash, tree-sitter parse, and one symbol query per parsed file.
- Pass: under 45 seconds, cold, on each reference machine. The report also states the time as a share of the 45 seconds, because resolve and later stages must fit in the same budget later.
- M0 compiles in the C grammar plus TypeScript, JavaScript, Python and Rust. Files in other languages are walked and hashed only.
