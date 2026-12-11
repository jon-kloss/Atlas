# Merged blocks count towards the instance cap

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 18.5 draws far tiles as one merged block per module. SDD 19 caps 'building instances' at 4,000 per frame and draw calls at 200.

## Decision

Buildings plus merged blocks together are at most 4,000 instances per frame. Ground tiles and plates are not building instances; they count only against the 200 draw calls.
