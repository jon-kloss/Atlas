# Input gate: swap-chain thread by default, benchmark rate unchanged, "under 4 ms but inconclusive" accepted for M0

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

The M0 input latency row failed on the Mac (bug #50): `invoke` p99 8.3 ms, later 12.8 to 20.6 ms, against 4 ms. Cause: with vsync the main thread waits in the swap-chain acquire (Metal `nextDrawable`) for up to one refresh, and the webview delivers forwarded input on that thread. With the opt-in swap-chain thread (PR #52) the Mac measured p99 2.46 ms, p50 0.61 ms, error 2.59 ms, no backlog, no AppKit warnings seen by Jon (`docs/reports/m0/m1-mac-input-thread.json`, build 2c42056).

Three questions were put to Jon (QUESTIONS 14 to 16). Jon, 2026-12-11: "yes to all three, no appkit warnings".

## Decision

1. **The swap-chain thread becomes the default.** A dedicated thread does swap-chain acquire and present; the main thread keeps the window, forwarded input, camera, selection, encoding and submit, and never waits on that thread. SDD 18.6 is changed to say so.
2. **The input benchmark's synthetic rate and pacing stay as they are.** The 120-per-second, no-catch-up run was not better (p99 4.7 ms). `--synthetic-rate` and `--no-catch-up` remain diagnostic options only.
3. **For M0, a measured p99 under 4 ms with an "inconclusive" verdict is accepted for the input row.** On macOS the page timer steps in 1 ms and cannot be made finer for a page loaded through Tauri's custom scheme (read from WebKit source, not tested), so the error bound is about 2.5 to 3.4 ms and a "pass" verdict would need p99 at or below about 0.6 ms. The error model and verdict rules of decision 0006 are not changed; the gate report shows the row as inconclusive and records this acceptance as a deviation. A tighter clock is owed before 1.0.

## Not verified

- Anything on Windows (deferred, decision 0024): DXGI present off the window thread is untested.
- A clean gate run with the thread as the default: owed from the Mac once the default changes.
