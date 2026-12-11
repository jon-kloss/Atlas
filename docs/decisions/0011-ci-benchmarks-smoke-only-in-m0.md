# CI benchmarks are smoke tests during M0

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 19 says a regression over 10% fails the build. Hosted CI runners have no real GPU and noisy timing.

## Decision

During M0, CI runs format, lint, tests and a tiny-scale benchmark run that proves the harness works. Performance gating in CI is designed for the M6 gate ('every budget green in CI').
