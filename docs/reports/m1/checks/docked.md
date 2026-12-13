# Docked layout: hand check (story #128)

SDD 18.8 "Docked layout", SDD 17.3 "Transparent layer not available", SDD 17.1 regions, SDD 17.6 minimum window 1024 by 640, decision 0009 (in docked layout the map takes input natively).

## What it looks like

Three opaque webviews around the map rectangle, built from the same region components as the overlay:

| Webview | Where | Holds |
| --- | --- | --- |
| `topbar` | Full width, 48 px high | Identity bar (repository, branch, breadcrumb, zoom ladder), the hover readout, and "‹ Inspector" while the inspector is collapsed |
| `rail` | Left, below the top bar; 72 px, 352 px while a tool panel is open | Tool rail and the open tool's panel |
| `inspector` | Right, below the top bar; 420 px to start | The one-time notice, the inspector, then the minimap and legend, then the status area at the bottom |

The map is the rectangle left between them. It never becomes narrower than 240 logical px: when the window is too narrow, the inspector column gives way first, then the rail column. Collapsing the inspector also hides the minimap, legend and status area, because they sit in the same column.

## Steps for Jon (Mac)

Fetch ripgrep once:

```
cargo run --release -p atlas-testrepos -- fetch ripgrep
```

In one terminal:

```
pnpm --dir ui dev
```

In another:

```
cargo run --release -p atlas-app -- --layout docked ~/Library/Caches/atlas-test-repos/ripgrep
```

Check each line:

1. Top bar, rail column, map and inspector column tile the window with no gap and no overlap. No notice shows: the layout was forced.
2. Each webview shows live state. Click a building: the inspector shows it, and the top bar's breadcrumb follows. Point at buildings: the hover readout in the top bar follows the pointer.
3. Native map input: drag pans, right-drag rotates and tilts, the wheel and trackpad zoom, and the keys of `docs/reports/m1/checks/keyboard.md` work after one click on the map.
4. Select a file, click the map once, then press Cmd+Enter: the file opens in VS Code (this is new: before #128, Cmd+Enter did nothing while the map had the key focus).
5. Click a panel, then the map, then a panel again: each click lands where it was aimed, and keys go to whichever was clicked last.
6. Drag the inspector's left edge: the column and the map rectangle follow the drag with no lag you can see. While the city has not been moved by hand, the camera reframes it into the new rectangle.
7. Click "›" at the top of the inspector: it collapses, the map widens to the right edge, and "‹ Inspector" appears in the top bar. Click it: the inspector comes back at the width it had.
8. Open Lenses in the rail: the left column widens to show the panel beside the rail and the map narrows. Close it: the column goes back to 72 px.
9. Resize the window down to its minimum (1024 by 640), with Lenses open and the inspector dragged wide: the map stays at least 240 px wide, and the inspector gives way first.
10. Theme: start once with `--theme blueprint`. Before the pages paint there is no flash of another colour beside the map.
11. Unsaved edits: open a file in the Code tab, type a character, collapse the inspector and press Cmd+Q. The inspector opens again and asks about the unsaved edits.

### The notice

```
cargo run --release -p atlas-app -- --debug-opaque-page ~/Library/Caches/atlas-test-repos/ripgrep
```

The self-test fails and docked layout is chosen. The inspector column shows "Transparent layer not available." with the reason. Dismiss hides it for this run. It comes back on the next run, because "one time" cannot be remembered between runs until the settings file exists (M6).

### Memory of the three web processes (SDD 19)

With the app open on ripgrep and the map settled, in a third terminal:

```
ps -axo rss=,comm= | grep -i webcontent
```

Write down the three resident sizes in kB and their total. Then quit, start the app with `--layout overlay` on the same repository, run the same command, and write down the overlay layout's figure next to it.

## Not verified in the Linux container

- Everything above that needs a real map or a Mac. On Linux the map surface covers the webviews (`docs/reports/m0/docked-linux.md`), so docked layout does not work there; that is a known limit, not a bug.
- Verified here: with `--no-map --layout docked` under Xvfb (software rendering), the three webviews were placed with the gap for the map. Dragging the inspector handle with xdotool moved its column (420 to 580 px). Collapse moved "‹ Inspector" into the top bar, and expand brought the inspector back at 580 px. Opening Lenses widened the rail column to 352 px.
- Windows: not verified (decision 0024). Focus between the native map and the webviews there relies on the M0 `SetFocus` call, unchanged by #128.
