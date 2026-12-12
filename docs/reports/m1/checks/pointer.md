# Select and hover with the pointer: hand check (story #131)

SDD 17.2 mouse column: click selects, double-click zooms into, double-click on empty ground goes up one level, a click on empty ground clears the selection, the side buttons go back and forward. SDD 18.5: hover and click cost one tiny pick draw. SDD 19: input forwarding within 4 ms; the selection lands within a frame of the pick.

Fixed thresholds (#131, the forwarded path cannot read the system setting): a click is a press and release within 4 logical px; a double-click is two clicks within 500 ms and 5 logical px. Hover events go out at most 30 times a second and only when the target changes.

What the Linux container checked: the controller, pick plumbing and session events with a fake picker (`cargo test -p atlas-app`), the hover card in Chromium against the mock backend (`pnpm --dir ui e2e`). With `--no-map` (no renderer, any build) a CPU pick from the laid-out city stands in for the id buffer: a test path only, with file, module, district or region precision (no heights, no floors). Nothing below was checked in the container: there is no GPU and no display.

## Steps for Jon (Mac)

Open a test repository with the map on:

```
cargo run --release -p atlas-app -- ~/Library/Caches/atlas-test-repos/tokio
```

1. Click a building: it lights in the accent colour, and the selection is the file. Click a floor band: the file is selected (symbols need symbol ids in the pick, not in M1).
2. Click a module or district plate at the coarser levels: that module or district is selected.
3. Click empty ground off the city: the selection clears.
4. Press, move a little more than 4 px and release: the map pans, nothing is selected.
5. Double-click a building: the camera flies into it. Double-click empty ground: the camera goes up one level.
6. With a mouse that has side buttons: back returns to the last place, forward goes there again; the page does not navigate.
7. Move the pointer over buildings: a card beside the pointer names the building, its kind and path, with no visible lag; it hides while a button is held and over the panels.
8. Docked layout (`--layout docked`): the same name, kind and path show as a line at the top of the inspector panel.
9. Input latency is still under 4 ms at p99:

```
cargo run --release -p atlas-app -- --bench input --host-label m1-mac --out docs/reports/m1
```

## Results

| Date | Machine | Steps 1 to 8 | Input p99 | Notes |
| --- | --- | --- | --- | --- |
| | | | | |

Windows: builds in CI; behaviour not verified (decision 0024).
