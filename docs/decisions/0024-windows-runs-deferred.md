# Windows gate runs are deferred; M0 is judged on the Mac for now

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Decision 0017 judged the M0 gate on the M1 Mac for the reference budgets and on macOS and Windows for the overlay and input budgets. Jon ran the Mac checks on 2026-12-11 (frame pass, index pass, overlay works, input latency fails: bug #50). Nothing has been run on the Windows desktop.

## Decision

Jon, 2026-12-11: "i think for right now we can just run with this mac testing and save the windows related testing for later."

- Work continues on the Mac results alone. The Windows runs (frame, index, overlay, input, and the optional checks) are deferred, not dropped.
- The gate report keeps listing every Windows row as **missing**. They are never shown as passing.
- This does not change the SDD's budgets or platform list. The Windows rows remain owed before 1.0.

## Orchestrator's reading (confirmed by Jon, 2026-12-11: "yes that's the right reading")

- The M0 go or no-go no longer waits for Windows. It still waits for the input latency row on the Mac (SDD 23.1, bug #50), and it is still Jon's call.
- Known risk carried forward: the overlay (a transparent web layer over the native map) is unproven on Windows, and so is everything in the shell there. If it fails on Windows later, work built on it in the meantime may need rework. The docked layout (#13) is the fallback.
- Until Windows is run, sessions report Windows behaviour as *not verified*; CI on `windows-2025` still builds and tests.
