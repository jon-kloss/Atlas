# Compositing self-test and docked layout: Windows

Story #13. How to run and what to look for: `docked-run.md`.

**Status: not run yet.** To be filled in on the Windows desktop, Radeon RX 6700 XT (decision 0001). The cloud session that built this has no display and no GPU and did not see this system; the Windows code was only compiled (`cargo clippy --target x86_64-pc-windows-msvc`) and built by CI.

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

Expected: **measured** with `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)`, no prompt.

| Question | child | content |
| --- | --- | --- |
| Method used (from the `atlas self-test:` line, or "none") | | |
| Result at a normal start (passed, failed: why, assumed: why) | | |
| Result with `--debug-opaque-page` | | |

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
| `--layout overlay` still as in `overlay-windows.md` | | |

## Verdict

Self-test on Windows: measured / assumed / does not work (why). Docked layout on Windows: works / partly / no.
