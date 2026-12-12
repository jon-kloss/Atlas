# atlas-shots: the map screenshot suite

Issue #203, decision 0033. Fixed scenes of the map drawn offscreen by the real renderer (`MapRenderer`), compared with committed reference images on every pull request and push to `main`, and kept as a gallery Jon can open from the CI run.

## What it draws

`src/scenes.rs` lists the scenes (`SCENES`): a seeded synthetic city, a theme, an optional lens, a camera and whether district labels are on. Every scene is 640x360 physical pixels and is drawn from a fresh map, so no scene depends on another. Five frames a second apart are drawn and the last is kept, so the zoom level's minimum stay and any cross-fade have settled; lens switches cut (reduced motion).

The cities:

- the demo city: 100,000 buildings;
- a small city: 300 buildings;
- 1,000,000 buildings, with its districts grouped into regions by where they lie, so the far view draws region blocks (the synthetic generator makes no regions).

Together they show what the map draws at each level of detail (buildings, module blocks, district blocks, region blocks), both themes, every lens and labels.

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

- at most 0.5% of its pixels differ from the reference by more than 24 in some channel (`TOLERANCE` in `src/lib.rs`);
- and the sanity checks hold, which need no reference: at least 16 distinct colours, the city covers at least the scene's share of the frame, building instances drawn and within 4,000, draw calls within 200 (decision 0004), no batch without its buffer, glyphs drawn when labels are on.

The references come from Mesa lavapipe (llvmpipe) on Linux, which is what CI uses. On any other adapter (a real GPU, macOS, Windows) only the sanity checks decide; the comparison is still shown in the gallery for information.

## Regenerating the references

**A story that changes how the map looks regenerates the references in its own pull request and says so in the pull request body**, with the scenes that changed and why. Look at the new images before committing them.

On Linux with Mesa lavapipe and no GPU (a cloud session, or a container), as CI runs:

```
sudo apt-get install -y mesa-vulkan-drivers
ATLAS_REQUIRE_ADAPTER=1 cargo run --release -p atlas-shots -- update
```

`update` refuses on any adapter other than lavapipe. `--only <name>` regenerates some scenes. If the local Mesa and CI's differ by more than the tolerance, take the references from the failing CI run instead: the `map-screenshots` artifact holds every scene as drawn in CI (`<name>.png`); copy those into `crates/atlas-shots/references/`.

## Adding a scene

Add an entry to `SCENES` in `src/scenes.rs` (at most a dozen to start; each reference is about 100 KB), run `update --only <name>` and commit the new PNG.
