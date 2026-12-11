# M0 gate is judged without Linux and the integrated-Intel laptop

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

SDD 19 names two reference machines and SDD 23.1 requires the overlay proof on macOS, Windows and Linux. Jon has an M1 Mac and a Windows desktop with a Radeon RX 6700 XT (decision 0001). The integrated-Intel reference laptop and a Linux desktop are not available.

## Decision

- For M0, Jon accepts the integrated-Intel reference rows and all Linux rows as **missing**.
- The gate report still lists every one of those rows and marks it "missing (accepted for M0, decision 0017)". They are never shown as passing, and the Windows desktop never fills a reference row.
- The M0 go or no-go is judged on the M1 Mac for the reference budgets, and on macOS and Windows for the overlay and input budgets. Numbers from the Windows desktop are reported as an additional machine.
- This does not change the SDD's budgets, reference machines or platform list. The missing rows remain owed before 1.0: the M6 gate needs every budget green and installers on three systems.

## Orchestrator's follow-up (working assumption, not yet confirmed by Jon)

A research story on how the native map and the web layer can share a window on Linux is scheduled between M0 and M1 (see `docs/plan/backlog.md`).
