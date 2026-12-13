# Keyboard controls: hand check (story #132)

SDD 17.2 keyboard column, SDD 17.4 "Full keyboard use". Everything the mouse does on the map can be done from the keyboard. The scene does not draw the focus ring yet (a Scene or Renderer story); until it does, watch the focus in the snapshot (`focus` in the state probe or the `focusChanged` events) and the selection highlight.

## The keys

| Key | Does |
| --- | --- |
| Arrow keys | Pan; once a building has the keyboard focus, move the focus to the nearest building in view that way (up is away from you). With nothing that way in view, the view pans one step instead |
| W A S D | Always pan |
| + and - | Zoom |
| Q and E | Rotate |
| R and F | Tilt |
| Home | Fit everything |
| Tab | On the map with no building focused: focus the selected building if it is in view, else the building nearest the centre. Pressed again: focus moves on to the first panel. Shift+Tab from the first panel comes back to the map |
| Enter | Select the focused building; pressed again on the selected one: zoom into it |
| Backspace | Up one level |
| Esc | Clear the keyboard focus; pressed again, clear the selection |
| 2 | Switch between 3D and 2D |
| Alt+Left, Alt+Right | Back and forward through the view history |

Enter, Backspace, Esc, Tab, 2 and Alt+arrows act once per press; holding them does not repeat. Keys typed while focus is in a panel or a text field never reach the map. A Ctrl, Alt or Command shortcut never moves the map, except Alt+Left and Alt+Right.

## Steps for Jon (Mac)

Fetch ripgrep once:

```
cargo run --release -p atlas-testrepos -- fetch ripgrep
```

In one terminal:

```
pnpm --dir ui dev
```

### Overlay layout

In another terminal:

```
cargo run --release -p atlas-app -- --layout overlay ~/Library/Caches/atlas-test-repos/ripgrep
```

Wait for the map. Click once on empty ground near the centre, then check each line:

1. Tab: the state shows a focused file near the centre (no camera move). The selection is unchanged.
2. Arrow keys: the focus moves to the next file that way. Press Q a few times to rotate, then the arrows again: up is still away from you.
3. Keep pressing one arrow: when the focus nears the edge of the view the camera pans to bring it back to the centre; past the last file in view the view pans.
4. W A S D pan while a file is focused; the focus stays.
5. Enter: the focused file is selected (highlight, inspector). Enter again: the camera flies into it.
6. Backspace: the camera goes up one level.
7. Alt+Left, then Alt+Right: back and forward through the places visited.
8. 2: the map switches to 2D; 2 again: back to 3D.
9. Esc: the focus clears, the selection stays. Esc again: the selection clears.
10. Tab twice: the second Tab moves focus to the first panel (a visible focus ring on it). Shift+Tab: back to the map. Type in any panel text field, including the key 2 and Backspace: the map does not move or switch.
11. Backspace and Alt+Left on the map never reload or navigate the page.

### Docked layout

```
cargo run --release -p atlas-app -- --layout docked ~/Library/Caches/atlas-test-repos/ripgrep
```

Click the map area once (keys reach the native window only while it has focus), then repeat steps 1 to 9. Write down what Tab does when a building already has the focus: in docked layout moving on to the panels is the operating system's job and may differ.

### Input latency

One input bench run to confirm the key p99 still meets SDD 19 (4 ms), steps in `docs/reports/m0/input-run.md`.

## Not verified in the Linux container

Everything above that needs a window or a display. Windows: not verified (decision 0024).
