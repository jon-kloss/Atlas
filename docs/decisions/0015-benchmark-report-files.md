# Where benchmark reports live

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

M0 measurements come from Jon's machines and must be kept. Reports must not leak personal paths or hostnames (handoff rule 6).

## Decision

Reports are committed under `docs/reports/m0/`, named by a host label Jon chooses (not the real hostname), with no user paths inside.
