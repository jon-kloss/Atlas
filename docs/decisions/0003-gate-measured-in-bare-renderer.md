# The 1,000,000-building gate is measured in the bare renderer

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

SDD 23.1 asks for 1,000,000 synthetic buildings at 60 frames per second from 'a bare renderer'. The shipped app composites a webview over the scene, which has its own cost.

## Decision

The gate number is the bare renderer window. The same path is also run inside the Tauri shell with the webview composited on top, and that number is reported beside it (not gated in M0).
