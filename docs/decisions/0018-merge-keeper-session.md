# A merge-keeper session keeps pull requests current and green

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

With up to three story sessions working at once, pull requests fall behind `main` and collide in shared files (root `Cargo.toml`, `Cargo.lock`, `AGENTS.md`, CI workflow). The handoff had the orchestrator and the story sessions deal with this.

## Decision

- One extra standing session, the **merge keeper**, watches open story pull requests. It merges `main` into a pull request's branch, resolves mechanical conflicts, makes sure CI is green, and tells the orchestrator when a pull request is ready to merge.
- It brings branches up to date by merging `main` in, not by rebasing, and never force-pushes. Pull requests are squash-merged, so the result on `main` is the same.
- It resolves conflicts in shared configuration files itself. A conflict inside source code where two stories changed the same logic goes to the orchestrator; it does not guess.
- It never merges a pull request. The orchestrator still reviews each pull request against its acceptance criteria and is the only one that merges.
- It is woken by the orchestrator (after each STORY COMPLETE and each merge) and by an hourly scheduled check.

This adds to the handoff's section 7; nothing else in it changes.
