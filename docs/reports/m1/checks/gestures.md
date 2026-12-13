# Trackpad and touch gestures, and tilt that follows zoom: hand check (story #133)

SDD 17.2, "Trackpad or touch" column, and "Tilt follows zoom automatically, steeper when far and lower when close, until the user sets it by hand." No session machine has a trackpad or a touch screen: everything below is unit-tested with recorded event sequences only, until Jon tries it.

## What the map does

| Gesture | Does | Where it comes from |
| --- | --- | --- |
| Two-finger scroll on a trackpad | Pan: the map moves the way a scrolled page does | `wheel`, pixel deltas, read as a trackpad by `classifyWheel` (`ui/src/input/gesture.ts`) |
| Shift + two-finger scroll | Tilt (a trackpad cannot send a two-finger vertical drag apart from a scroll) | `wheel` with Shift |
| Pinch on a trackpad, or Ctrl + scroll | Zoom about the pointer | `wheel` with `ctrlKey` (WebKit and WebView2 both send a pinch this way) |
| Two-finger twist on a trackpad | Rotate about the fingers | WebKit `gesturechange` rotation (macOS only); its scale is ignored, so a pinch zooms once |
| Mouse wheel | Zoom about the pointer, as before | `wheel`, line deltas or whole pixel notches of 50 or more |
| One-finger drag on a touch screen | Pan | touch pointers, `Gestures` |
| Two-finger pinch, twist, vertical drag on a touch screen | Zoom, rotate, tilt. Two fingers lock to one of the three once it passes its threshold (spread 10%, turn 10 degrees, both fingers 15 px the same way up or down) until a finger lifts | touch pointers |
| Tap | Select; on empty ground, clear the selection | touch pointers, as a click |
| Double tap | Zoom into; on empty ground, up one level | as a double-click |
| Two-finger tap | Up one level | touch pointers |
| Three-finger tap | Fit everything | touch pointers |
| Any zoom | The tilt follows the distance: 20 degrees from straight down at the fit-all view, 60 degrees where Symbols level begins (the median file 240 px wide), linear in the logarithm of the distance between. Flights land on the same curve | `crates/atlas-app/src/nav/auto_tilt.rs` |
| Any tilt by hand (R, F, Shift + right-drag, Shift + scroll, two-finger vertical drag) | Tilt stops following zoom for the rest of the run | |

Assumed for M1 and to check by hand: pinch and twist cannot happen in one two-finger move on a touch screen; the first to pass its threshold holds until a finger lifts. The input bench's synthetic wheels are sent as a sixteenth of a line, the same one pixel as before, so they still zoom.

A tap is all fingers down and up within 250 ms and 10 px. A double tap is a second one-finger tap within 500 ms and 30 px.

## Steps for Jon (Mac)

Fetch ripgrep once:

```
cargo run --release -p atlas-testrepos -- fetch ripgrep
```

In one terminal:

```
pnpm --dir ui dev
```

### Overlay layout, built-in trackpad

In another terminal:

```
cargo run --release -p atlas-app -- --layout overlay ~/Library/Caches/atlas-test-repos/ripgrep
```

Wait for the map. Write down for each row: works, works but feels wrong (say how), or does nothing.

1. Two-finger scroll up, down and sideways: the map pans and does not zoom. Flick and lift: the pan coasts (momentum) and stops.
2. During the coast, click a building: it is selected.
3. Pinch out and in over a building: the map zooms about the fingers, once per pinch (not twice as fast).
4. Twist two fingers: the map rotates with them.
5. Shift + two-finger scroll up and down: the map tilts.
6. A plugged-in mouse wheel, if one is at hand: it still zooms.
7. Tilt that follows zoom: press Home, then zoom in step by step with the pinch to a single file and out again. The view looks more nearly straight down far out and lower toward the horizon close in. Note at each level (Systems, Modules, Files, Symbols) whether the tilt feels right, too steep or too flat.
8. Press R once, then zoom in and out: the tilt no longer changes with zoom.
9. Two-finger tap and three-finger tap: macOS normally takes them (secondary click, look up). Write down whether the map does anything.

### Docked layout

```
cargo run --release -p atlas-app -- --layout docked ~/Library/Caches/atlas-test-repos/ripgrep
```

Docked layout takes native window events (decision 0009), which this story does not change: expect two-finger scroll to zoom as it did before, and pinch and twist to do nothing. Tilt still follows zoom. Write down what each of rows 1 to 8 does.

### Input latency

The bench sends pointer, wheel and key events only; gestures add no records to it, and its wheels still zoom. One input bench run to confirm the counts and the wheel p99 are as before, steps in `docs/reports/m0/input-run.md`.

## Not verified in the Linux container

Everything above that needs a window, a trackpad or a touch screen. Touch screens on any system and Windows precision touchpads: not verified (decision 0024 for Windows). WebKitGTK and WebView2 send no twist gesture events: rotate there needs touch pointers or the keyboard.
