# How test repositories are pinned

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 23.2 lists the test projects but no commits.

## Decision

Each repository is pinned to its latest stable release tag as of 2026-12-11, or the default-branch head where a project has no tags. The orchestrator records the exact commit hashes in `docs/plan/test-repos.md` and in the fetcher's manifest. Changing a pin needs a new decision record.
