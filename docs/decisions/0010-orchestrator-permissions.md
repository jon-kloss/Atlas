# Orchestrator may push planning files to main and merge story pull requests

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

The handoff lets the orchestrator commit planning files straight to `main` and squash-merge story pull requests. The orchestrator asked Jon to confirm.

## Decision

Confirmed. The orchestrator may push planning files (`AGENTS.md`, `CLAUDE.md`, `docs/plan/`, `docs/decisions/`) directly to `main`, and may squash-merge a story pull request once CI is green and its review checks pass. All code still goes through pull requests. Force pushes, history rewrites and repository-setting changes still need Jon.
