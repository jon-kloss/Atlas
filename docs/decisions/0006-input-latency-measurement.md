# How the 4 ms input-forwarding budget is measured

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 19 and 18.8: forwarded pointer and key events must reach the renderer within 4 ms of the webview receiving them. No start point, end point or statistic is given.

## Decision

Start: the moment the JavaScript event handler runs in the webview. End: the moment the event reaches the renderer's input queue on the main thread. Pass when the 99th percentile is at most 4 ms over at least 10,000 pointer, wheel and key events, per operating system. Mean, median, 95th percentile and maximum are also reported.
