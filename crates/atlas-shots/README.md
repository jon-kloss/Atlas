# atlas-shots: the map screenshot suite

Issue #203, decision 0033. Fixed scenes of the map drawn offscreen by the real renderer (`MapRenderer`), compared with committed reference images on every pull request and push to `main`, and kept as a gallery Jon can open from the CI run.

## What it draws

`src/scenes.rs` lists the scenes (`SCENES`): a seeded synthetic city, a theme, an optional lens, a camera and whether labels are on (the label pass, #111, with made-up names). Every scene is 640x360 physical pixels at a fixed quality, HDR with 4x MSAA (`QUALITY`, #113), and is drawn from a fresh map, so no scene depends on another. Five frames a second apart are drawn and the last is kept, so the zoom level's minimum stay and any cross-fade have settled; lens switches cut (reduced motion).

The cities:

- the demo city: 100,000 buildings;
- a small city: 300 buildings;
- 1,000,000 buildings, with its districts grouped into regions by where they lie, so the far view draws region blocks (the synthetic generator makes no regions).

Every city carries the viewer's seeded stand-in symbols (`synthetic_floors`), so the close-up of one tower is at the Symbols zoom level and shows facade floors (#107). Together the scenes show what the map draws at each level of detail (buildings with floors, buildings, module blocks, district blocks, region blocks), the flat 2D map (#115, `ModeSwitch::start_in_2d`), both themes, every lens and labels. The gallery and `summary.txt` give each scene's zoom level and what it drew.

## Frames along paths and moments (#117)

Besides the settled scenes there are:

- six frames of the scripted fly-over (`path-0000` to `path-3000`, frames of 3,600 of `atlas_scene::camera_path`, which carries the camera through every zoom level), settled, Night;
- `Moment` scenes drawn with motion on at fixed clock times, from a fresh map: a cross-fade 40 ms and 120 ms in (`fade-out-early`, `fade-out-mid`: street level back out to the district view, where the near buildings merge into blocks), the switch to the 2D map 150 ms in (`mode-switch-mid`), the lens blend from Size to Structure 200 ms in (`lens-switch-mid`) and a selected tower (`night-highlight`, #109);
- ribbons (#437), from seeded synthetic links (`synthetic_ribbon_table`): the district highways at the whole-city view in Night (`night-highways`: solid, thinner, dashed and dotted side by side) and over the flat 2D map in Blueprint (`blueprint-highways-2d`, drawn see-through over the plates), and a focused tower's module highways with direction pulses kept at a fixed clock time (`night-ribbons-focus`) and as static arrows with reduced motion (`night-ribbons-still`);
- landmarks and hubs (#557, #604) on the demo city with ten landmarks and three hubs marked by a fixed rule: the whole view at Systems level in Night (`night-landmarks-whole`), with the district highways (`night-landmarks-highways`: landmark names and hub marks on a box of the ground colour over the ribbons) and in Blueprint (`blueprint-landmarks-whole`: the theme's landmark and hub colours), and a closer view at Modules level (`night-landmarks-district`);
- quality rungs (#114): `night-highlight-no-bloom` and `night-district-no-aa`. The half-resolution bloom rung differs from the full one by at most 9 in any channel on these scenes, under the tolerance, so it has no reference of its own.

Not covered: hover highlight (only the selection is drawn), the governor's own stepping (it needs real frame times), low-power mode (#116).

## Commands

Draw every scene, compare it with the references and write the gallery:

```
cargo run --release -p atlas-shots -- write --out target/shots
```

It writes `target/shots/index.html`, a PNG per scene and `summary.txt`. For a scene that fails it also writes `failures/<name>.actual.png`, `.expected.png` and `.diff.png` (magenta: over the threshold; yellow: different but under it). It exits 1 when a scene fails. `--only <name>` (repeatable) limits it to some scenes.

The same comparison runs as a test, which writes the gallery to `target/shots` (or `$ATLAS_SHOTS_OUT`):

```
cargo test -p atlas-shots
```

Both skip without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`.

## Pass or fail

A scene passes when:

- at most 0.2% of its pixels differ from the reference by more than 24 in some channel (`TOLERANCE` in `src/lib.rs`);
- and the sanity checks hold, which need no reference: at least 16 distinct colours, the city covers at least the scene's share of the frame, building instances drawn and within 4,000, draw calls within 200 (decision 0004), no batch without its buffer, glyphs drawn when labels are on.

The tolerance comes from measurement. References drawn with Mesa 25.2.8 (LLVM 20.1.2, Ubuntu 24.04 container) compared in CI with Mesa 26.2.4 (LLVM 22.1.2, ubuntu-26.04 runner), every one of the first 12 scenes (over two CI runs): at most 0.031% of pixels over the threshold (72 of 230,400), at most 738 pixels different at all, largest channel difference 166 (single edge pixels). Large city scenes differ by at most 9 in any channel. A deliberate change (a camera moved) puts 3% to 40% of pixels over the threshold.

The references come from Mesa lavapipe (llvmpipe) on Linux, which is what CI uses. On any other adapter (a real GPU, macOS, Windows) only the sanity checks decide; the comparison is still shown in the gallery for information.

## Regenerating the references

**A story that changes how the map looks regenerates the references in its own pull request and says so in the pull request body**, with the scenes that changed and why. Look at the new images before committing them.

On Linux with Mesa lavapipe and no GPU (a cloud session, or a container), as CI runs:

```
sudo apt-get install -y mesa-vulkan-drivers
```

```
ATLAS_REQUIRE_ADAPTER=1 cargo run --release -p atlas-shots -- update
```

This is the command a failing run names (`REGENERATE` in `src/lib.rs`).

`update` refuses on any adapter other than lavapipe on Vulkan or when the device cannot draw `QUALITY` (as does `write` on lavapipe; elsewhere the reduced quality is shown in the summary), does not write a scene that fails the sanity checks (and then exits 1), and prints for each scene whether it changed from the reference it replaced. `--only <name>` regenerates some scenes. If the local Mesa and CI's differ by more than the tolerance, take the references from the failing CI run instead: the `map-screenshots` artifact holds every scene as drawn in CI (`<name>.png`); copy those into `crates/atlas-shots/references/`.

## Adding a scene

Add an entry to `SCENES` in `src/scenes.rs` (at most 32, #437; each reference is 15 to 195 KB, 2.3 MB in all before the ribbon scenes), run `update --only <name>` and commit the new PNG.
