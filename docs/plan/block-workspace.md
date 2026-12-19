# Desktop block workspace

[Decision 0044](../decisions/0044-desktop-block-view.md) records the scope of the Three.js block view in the React overlay. The native wgpu map remains available. The docked surface, benchmarks, native layout lock and snapshot viewer are unchanged.

## Try it

Build both layers as described in [AGENTS.md](../../AGENTS.md). Open a repository in overlay mode. To try the same files every time, use `testdata/fixture-repo`. The browser preview uses a separate mock index.

1. Zoom toward a folder. Switch the label control to Files, then use Files in view to filter visible paths. Select a block or a filename to open the inspector. Use the normal repository search to look outside the viewport.
2. Select **Ask** below **Outline** in the left rail, or press **Ctrl+Shift+K** (**Cmd+Shift+K** on Mac) to ask from the header. Both use the same draft and grow as you type. Use **Shift+Enter** for a new line. In `testdata/fixture-repo`, ask `Where is core/src/lib.rs?` and press Enter. The map moves to the file and the Ask panel shows the result. Choose **Explain this file** to explore its symbols. **Ctrl+K** or **Cmd+K** still opens ordinary search.
3. Open Flows and choose two indexed files. The arrows describe dependency direction. Atlas checks the reverse direction when no forward path exists. Follow the steps or play the path. Closing the panel pauses playback. In the search mock, trace `Cargo.toml` to `.github/workflows/ci.yml` and swap the endpoints to try a long cycle.
4. Pin a note and export the investigation from Share. Notes are in memory for this session. JSON exports can include repository paths and note text. Review them before sharing.
5. Use Native map for the original map and Block map to return.

## Check it against Atlas itself

From the repository root on Windows, run `target\release\atlas-app.exe . --layout overlay`. To try a different repository, open the executable again and drop the repository folder on the opening screen, or pass its path in place of the dot.

- Find `crates/atlas-index/src/cold.rs` and open Connections. Once link resolution finishes, the imports should include `crates/atlas-index/src/nodes.rs`. This should work on a cold open, before any file is saved. Link queries must use the latest graph even if the inspector still owns the original symbol lookup.
- Ask `Where is crates/atlas-index/src/nodes.rs?` and check that the camera frames the file. Ask `What depends on this?` for the reverse lookup. If several files match a name, choose a path from the results. Trace `cold.rs` to `nodes.rs` in Flows to inspect the dependency path.
- Zoom into a file and save an ordinary source change. When the index refreshes, the map should keep its position relative to the nearest surviving file. Fit map returns to the overview.

## Windows verification on 18 December 2026

On a Windows x64 development machine, the optimized executable opened `crates/atlas-index` cold with 75 files. Before any edits, `src/cold.rs` showed 33 symbols and four imported files. Flows played the two-stop path to `src/nodes.rs`. Asking for its direct dependants returned five files including `src/cold.rs`. Starting without arguments and choosing Atlas from Recent repositories opened the 1,578-file working tree. These are local observations, not milestone performance results.

## Data and limits

- The block view places up to 65,536 files by line count, with the count shown in the footer. Zoom in to expand groups. A frame can show at most 4,000 building instances, 60 labels and 150 ribbons. Use Files in view for names that do not fit.
- Plot positions are reserved per repository in local webview storage. If storage is full or unavailable, reservations last for the session. The native layout lock stays independent.
- The legend at the bottom right shows the current colour scale and height measure. Expand it for connection settings and keyboard controls. Cyan arrows point in from dependants and amber arrows point out to dependencies. Exact and resolved links are solid, likely links are thinner and possible links are dashed. Large sets combine into wider bundles. In long flows the visible arrows follow the selected step.
- In 2D the shade reflects the height measure. Open Outline to search the mapped files and sort by path, lines or relative height. Select a file to inspect its connections. Search previews restore the previous camera on Escape.
- On the canvas, use WASD to pan, Q/E to rotate and R/F to tilt. Tab moves focus to a building, arrow keys move between buildings, and Enter selects. Press 2 for a top-down view or Home to fit the map.
- Ask Atlas uses local commands, deterministic prompt matching and indexed evidence. There is no model connection. The prototype's scripted conversations and simulated integrations are demo material. History, symbols and paths depend on what the index contains.
- Flows follows one shortest indexed path between two files. It excludes Possible edges and cannot establish runtime order. [Issue #623](https://github.com/jon-kloss/Atlas/issues/623) covers exploring callers and methods without a known destination.
- The browser preview and the Windows build exercise different data sources. Browser tests alone do not verify native indexing, WebView rendering, native shutdown or the performance gates.
