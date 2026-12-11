# M0 gate: go, on the Mac results

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

`docs/reports/m0/GATE.md` as of commit 21718cf: 12 required rows: 4 pass (frame p99 and max, index cold, overlay on macOS), 0 fail, 1 inconclusive (input latency on macOS, 2.52 ms measured against 4 ms, accepted by decision 0025), 2 missing (Windows, deferred by decision 0024), 5 missing and accepted (decision 0017). The orchestrator recommended go for M1 on macOS with five items carried forward.

## Decision

Jon, 2026-12-11: "yes, M0 is a go". M1 planning starts.

## Carried forward (owed before 1.0 unless noted)

1. Every Windows row: overlay, swap-chain thread, input latency, frame, index (decision 0024).
2. Input latency is inconclusive, not a pass; a tighter page clock is owed (decision 0025).
3. The reference Mac is an M1 Pro with 16 GiB, not the SDD's M1 Air with 8 GB.
4. Integrated-Intel and Linux rows (decision 0017).
5. Frame, index and overlay were measured on `3f0fed1`, before the swap-chain thread; input on `5f10bb4`. A frame re-run and the hand check of the thread (resize, minimise, cover, move between displays, close) on current `main` were offered as optional and not done at the time of the decision.
