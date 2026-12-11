# Measure an in-webview renderer beside the overlay in M0

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Research for M0 found several unconfirmed points in the SDD's interface design (a native wgpu scene under a transparent Tauri webview): no official example, a window-style change needed on Windows, a likely different approach needed on Linux, and a 4 ms input budget that is hard to measure on WebKit. Jon asked whether the interface should instead be a plain web client that draws the map itself.

## Decision

- **The SDD design stands.** Atlas continues with the native renderer under a transparent webview (SDD 2, 18.8).
- M0 gains one story (#16): the same renderer compiled to WebAssembly, drawing the same city inside the webview and running the same camera benchmark. Its numbers appear in the M0 gate report beside the native ones, without verdicts.
- The Tauri shell story (#11) is started as early as its dependencies allow, so the overlay answer on macOS and Windows arrives early.
- If the overlay works and meets its budget, nothing changes. If it does not, Jon decides between docked layout (the SDD's fallback) and the in-webview route, with measurements for both.
- This adds roughly two days of session work to M0's scope, accepted by Jon.
