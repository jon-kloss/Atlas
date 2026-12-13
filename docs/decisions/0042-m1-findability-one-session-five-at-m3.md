# 0042: M1 findability is judged on one session run by Jon; the five-developer test moves to M3

Date: 2026-12-13. Decided by Jon.

## Context

SDD 23.1 makes "Five developers each find three named things in an unfamiliar repo" part of the M1 gate, and decision 0028 set the pass rule (all five find all three 3D targets within 180 seconds each). Jon works alone and cannot recruit five developers now: "theres no way i get 5 developers. im one guy. so we shouldnt do that test unless you have another way". There is no automated substitute: the test asks whether a person can read the map.

## Decision

The orchestrator proposed one session run by Jon with the five-person test moved to M3. Jon: "i wouldnt say i completely know atlas' controls so im confident i can test and let you know what works and what needs iteration."

1. **The M1 gate's findability item is one session, participant P1, run by Jon on the Mac**, on sheet P1 as written (ripgrep in 3D, excalidraw in 2D; he has worked in neither), timing himself. The pass rule is unchanged for that one session: all three 3D targets found within 180 seconds each. 2D is recorded beside it and does not fail the gate.
2. **The five-developer test moves to M3**, where SDD 24 already repeats findability. By then search and a bundled build exist; the kit is to be made self-run so no facilitator is needed.
3. Jon also reports what worked and what needs iteration; those notes become issues.

## What this does not decide

- The SDD 24 risk "3D is harder to read than 2D for real work" stays **open**. One participant who built the product is weak evidence: it can show the map is unusable, it cannot show that strangers read 3D as well as 2D. The gate report must say so.
- The M3 and M6 findability tests keep five participants.

## Consequences

- The gate report (`atlas-bench gate --milestone m1`) and `findability check` accept one recorded participant for M1 and name this decision in the row.
- SDD 23.1, 23.3 and 24 wording is owed by the orchestrator.
- A story for the self-run kit is written when M3 is planned.
