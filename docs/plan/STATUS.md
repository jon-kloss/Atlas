# Orchestrator status

The orchestrator's memory. A fresh orchestrator resumes from this file, `AGENTS.md`, `dependency-map.md` and the open issues and pull requests.

Last updated: 2026-12-11

## Phase

**Phase 4 (run the build), milestone M0.** Jon gave the go-ahead on 2026-12-11.

## Done

- Phase 1: SDD read in full; 15 questions sent; Jon answered (machines: M1 Mac and a Windows desktop with a Radeon RX 6700 XT; yes to every other assumption). Recorded as decisions 0001 to 0015.
- Phase 2: `AGENTS.md` and `CLAUDE.md` on `main`.
- Phase 3: labels and seven GitHub milestones created; M0 stories #2 to #16 written in full; `backlog.md`, `dependency-map.md`, `test-repos.md`, `research-m0.md`, `QUESTIONS.md` written.

## In progress

- #2 Workspace scaffold, licence, CI: implementation session started 2026-12-11 (model sonnet), branch `story/2-workspace-scaffold`. Session id is in the issue comment on #2.

## Waiting on Jon

- Nothing blocking. `QUESTIONS.md` items 3 to 8 have working assumptions and are raised at the M0 gate.

## Blocked

Nothing unexpected. Every story except #2 is `status:blocked` on its dependencies.

## Next actions

1. Review and merge #2 when its session reports STORY COMPLETE.
2. When #2 merges, mark #3, #4, #5, #6, #9 ready and start #3, #5, #6. Start #11 as soon as #6 merges (decision 0016).
3. Start the functional test session after the first merge.
4. Ask Jon to run each benchmark as its story merges: #8 and #10 first.

## How sessions are run here

- Sub-sessions are cloud sessions created by the orchestrator, one story each, on the model in the story's `model:` label, each with its own fresh clone (this meets the handoff's "isolated worktree" contract). They report back with messages in the formats in `AGENTS.md`.
- Sessions have no GPU and no display. Every gate number comes from Jon's machines through report files in `docs/reports/m0/`.

## Last decisions

- 2026-12-11: decisions 0001 to 0015 (see `docs/decisions/`).
- 2026-12-11: decision 0017: Linux and the integrated-Intel laptop are accepted as missing for M0; gate judged on the M1 Mac, and on macOS and Windows for the overlay.
- 2026-12-11: decision 0016: keep the SDD overlay design, add story #16 (in-webview WebAssembly comparison), start #11 early.
- 2026-12-11: orchestrator may push planning files to `main` and squash-merge story pull requests (0010).
