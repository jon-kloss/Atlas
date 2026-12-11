# Input in docked layout

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 18.8 says the webview receives all input, but docked layout exists for systems where layering fails.

## Decision

In docked layout the map rectangle is not covered by a webview and takes input natively from the window. The 4 ms forwarding budget applies only to overlay layout.
