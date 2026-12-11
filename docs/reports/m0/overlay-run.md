# Running the overlay check (#11)

How to run the Tauri shell (`crates/atlas-app`) and what to look at. The results go into `overlay-macos.md`, `overlay-windows.md` and `overlay-linux.md` in this folder.

## Once per machine

- Rust: the toolchain in `rust-toolchain.toml` installs itself through rustup.
- Node.js 22 and pnpm 10.28.0 (`corepack enable` then `corepack prepare pnpm@10.28.0 --activate`, or install pnpm directly).
- From the repository root: `pnpm --dir ui install --frozen-lockfile`

## Dev build (two terminals, from the repository root)

```
pnpm --dir ui dev
cargo run -p atlas-app -- --overlay-check
```

The first command serves `ui/` on `http://localhost:5173`; the second builds the shell in dev mode, which loads the page from that server. This is what `tauri dev` does, without needing to pass arguments through the Tauri CLI.

Then again with the other layering mode:

```
cargo run -p atlas-app -- --overlay-check --layering content
```

## Bundled build

```
pnpm --dir ui tauri build --bundles app        # macOS: target/release/bundle/macos/Atlas.app
pnpm --dir ui tauri build --bundles nsis       # Windows: installer under target/release/bundle/nsis/
```

`pnpm --dir ui tauri ...` runs the Tauri CLI from the repository root, where it finds `crates/atlas-app/tauri.conf.json`; it builds `ui/` into `ui/dist` first and embeds it. On macOS, start the bundled app from a terminal so the overlay-check lines are visible:

```
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --overlay-check
target/release/bundle/macos/Atlas.app/Contents/MacOS/* --overlay-check --layering content
```

`target/release/atlas-app` (`atlas-app.exe` on Windows) is the executable of the **last** build that ran: after `pnpm --dir ui tauri build` it is the bundled one, which embeds `ui/dist` as it was at build time (rebuild the bundle after changing `ui/`). After `cargo run --release -p atlas-app` it is a build that loads the page from the dev server, so it needs `pnpm --dir ui dev` running in a second terminal; do not use it as the bundled build.

## Options

| Option | Meaning |
| --- | --- |
| `--overlay-check` | Print one line of facts at start-up (OS, layering mode, window transparency and webview background from the config, decorations, adapter, backend, surface format, alpha mode, present mode, surface size in physical pixels, scale factor) and frame counts every 5 seconds, to the terminal |
| `--layering child` | Default. A bare window is created, the map's surface is attached first, then the webview is added as a child of the window, above it |
| `--layering content` | The webview is the window's content and the map's surface is attached to the window afterwards |
| `--no-orbit` | Keep the camera still |

The camera turns once around the city every 90 seconds so compositing can be judged in motion, until the first forwarded input (#12) takes over; see [`input-run.md`](input-run.md) for the controls.

## What to look for

For each layering mode:

1. **Scene under panels.** The moving city fills the window. Two panels sit near the top corners and a line of amber text sits in the top middle.
2. **Translucent panel** (left, "Translucent panel"): the city shows faintly through it.
3. **Opaque panel** (right): nothing of the city shows through it.
4. **Text over the scene**: the amber line is crisp, with no box or halo around it.
5. **Resize**: drag a window edge and corner, maximise, restore. The panels stay at the top corners, the city fills the whole window without stretching or a gap, and both layers stay aligned.
6. **Flicker**: any flashing, white or black frames, during normal running or resizing.
7. **Move between displays** (if there are two with different scaling): the city stays sharp and fills the window.
8. **Failure modes to name if seen**: the city covers the panels; only the panels show over black, white or the desktop; the window is see-through to the desktop.

Paste the start-up `atlas overlay-check:` line and one frame-count line into the report. Frame rates in these lines are paced by vsync and a wake-up timer; they are not benchmarks.

## Filling in the result file

`atlas-bench gate` counts an overlay row only when all three hold:

- the `Host label` line in the machine table holds the exact label from `hosts.toml` (for example `m1-mac`), not a description;
- a report from that label, on that operating system, exists in this folder (for example `m1-mac-frame.json` or `m1-mac-input.json`);
- the `Verdict` line keeps its form, `Overlay works on <system>: <word>`, with exactly one word in place of the choices: `yes`, `partly` or `no`. Text after that word is kept as a note; the template text `yes / no / partly` reads as not filled in.

Anything else reads as missing or not valid in `GATE.md`.
