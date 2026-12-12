# 0033: Automated functional verification of main, with screenshots

Date: 2026-12-12. Decided by Jon.

## What Jon said

"where is our main verification session that is supposed to be running and checking main? it is supposed to be functionally testing all new merges to main taking screenshots and reports to make sure it is all still working? I think we should set up a playwright script or some other functional testing framework to make sure we are maintaining quality"

## State before

A fresh functional test session ran for every batch of about five merges (batches 1 to 16) and sent one TEST REPORT, recorded in `docs/plan/STATUS.md`. Screenshots those sessions took were looked at inside the session and not kept. Nothing checked what the map or the web layer look like on every merge.

## Decision

1. Every merge to `main` is verified by automated functional tests in CI, and those tests keep screenshots as CI artifacts that Jon can open.
2. Two suites, each its own story:
   - a map screenshot suite: fixed scenes drawn offscreen by the real renderer, compared with committed reference images and uploaded as a gallery (#203);
   - Playwright end-to-end tests of the web layer in a browser against the mock backend, with screenshots (#204, after #123).
3. A later story drives the real shell end to end (Tauri WebDriver on Linux under Xvfb). It is cut once the shell has panels to drive.
4. Test sessions stay, for the exploring a script cannot do (bad input, new stories used as a user would). They now run after about every three merges and name the CI screenshot artifacts they looked at.

## Limits to keep in mind

CI draws with a software adapter on Linux. It catches breakage and visible regressions; it does not prove the look, frame rate or input feel on Jon's Mac or Windows machine. Those stay checks for Jon in `docs/plan/QUESTIONS.md`.
