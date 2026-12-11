# Orchestrator status

The orchestrator's memory. A fresh orchestrator resumes from this file, `AGENTS.md`, `dependency-map.md` and the open issues and pull requests.

Last updated: 2026-12-11

## Phase

**Phase 3 (plan) complete. Waiting at the planning checkpoint for Jon's go-ahead.** No implementation session has been started. Do not start one until Jon says go.

## Done

- Phase 1: SDD read in full; 15 questions sent; Jon answered (machines: M1 Mac and a Windows desktop with a Radeon RX 6700 XT; yes to every other assumption). Recorded as decisions 0001 to 0015.
- Phase 2: `AGENTS.md` and `CLAUDE.md` on `main`.
- Phase 3: labels and seven GitHub milestones created; M0 stories #2 to #15 written in full; `backlog.md`, `dependency-map.md`, `test-repos.md`, `research-m0.md`, `QUESTIONS.md` written.

## In progress

Nothing.

## Waiting on Jon

- Go-ahead to start M0 implementation (handoff section 5 checkpoint).
- `QUESTIONS.md` items 1 and 2 (Intel reference laptop; Linux) shape the M0 gate. Items 3 to 7 have working assumptions.

## Blocked

Nothing. #2 is `status:ready`; every other story is `status:blocked` on its dependencies.

## Next actions after go-ahead

1. Start one implementation session for #2 (model: sonnet) with the handoff section 8 brief. Mark it `status:in-progress`.
2. When #2 merges, mark #3, #4, #5, #6, #9 ready and start #3, #5, #6.
3. Start the functional test session after the first merge.
4. Ask Jon to run each benchmark as its story merges: #8 and #10 first.

## How sessions are run here

- Sub-sessions are cloud sessions created by the orchestrator, one story each, on the model in the story's `model:` label, each with its own fresh clone (this meets the handoff's "isolated worktree" contract). They report back with messages in the formats in `AGENTS.md`.
- Sessions have no GPU and no display. Every gate number comes from Jon's machines through report files in `docs/reports/m0/`.

## Last decisions

- 2026-12-11: decisions 0001 to 0015 (see `docs/decisions/`).
- 2026-12-11: orchestrator may push planning files to `main` and squash-merge story pull requests (0010).
