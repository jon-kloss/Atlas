# Machines available for gate measurements

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 19 names two reference machines: an Apple M1 MacBook Air with 8 GB, and a 2021 laptop with integrated Intel graphics and 16 GB, with a 2560 by 1440 display. The M0 overlay gate (SDD 23.1) also needs macOS, Windows and Linux. No session can measure these: sessions run in Linux containers without a GPU.

## Decision

Jon can run benchmarks on two machines:

- An M1 Mac (macOS). Exact model and memory to be confirmed by the first benchmark report.
- A desktop PC with an AMD Radeon RX 6700 XT, on Windows.

Consequences, recorded so they are not papered over:

- The second reference machine (2021 laptop, integrated Intel graphics) is **not available**. The RX 6700 XT is much faster and does not stand in for it. Every budget that SDD 19 ties to that machine is reported as *missing*, not passing, until Jon decides otherwise.
- No Linux machine is available. The Linux overlay and input-latency gate rows are reported as *missing* until Jon decides otherwise.
- Open with Jon (raised at the planning checkpoint): how to cover the Intel reference machine and Linux.
