# Compositing self-test and docked layout: macOS

Story #13. How to run and what to look for: `docked-run.md`.

**Status: not run yet.** To be filled in on the M1 Mac (decision 0001). The cloud session that built this has no display and no GPU and did not see this system; the macOS code was only compiled (`cargo clippy --target aarch64-apple-darwin`) and built by CI.

## Machine

| Item | Value |
| --- | --- |
| Host label | |
| OS version | |
| CPU and cores | |
| GPU | |
| Display, resolution and scaling | |
| Commit | |

## Self-test method

Expected: **assumed** at a normal start, because Atlas has no Screen Recording permission and the test never asks for it. Record whether `--self-test-capture` (which may prompt) captured the window, and what it read.

| Question | child | content |
| --- | --- | --- |
| Method used (from the `atlas self-test:` line, or "none") | | |
| Result at a normal start (passed, failed: why, assumed: why) | | |
| Result with `--debug-opaque-page` | | |
| Result with `--self-test-capture` (and whether a prompt appeared) | | |
| Captures taken, capture time in total (ms) | | |
| First frame after start (ms) | | |
| Test done after page load / after start (ms) | | |
| Start-up flash seen (how long, acceptable?) | | |

## Log lines

```
child, auto:
child, --debug-opaque-page:
content, auto:
content, --debug-opaque-page:
```

## Docked layout (`--layout docked`, and an automatic docked start)

| Check | child | content |
| --- | --- | --- |
| Rail left and inspector right, opaque | | |
| City only between them, never over or through them | | |
| City framed in the middle of the map area | | |
| Drag moves, wheel zooms to the pointer | | |
| Right-drag rotates, Shift + right-drag tilts, middle-click frames | | |
| Keys after clicking the map (arrows, + -, Q E, R F, Home) | | |
| Keys reach the map again after clicking into the inspector and back | | |
| Mouse over the panels leaves the map alone | | |
| Resize keeps panel widths and the map area aligned | | |
| Notice on automatic docked start, none on `--layout docked` | | |
| `--layout overlay` still as in `overlay-macos.md` | | |

## Verdict

Self-test on macOS: measured / assumed / does not work (why). Docked layout on macOS: works / partly / no.
