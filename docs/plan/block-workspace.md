# Desktop block workspace

Jon requested the interactive Three.js blocks in the desktop app on 18 December 2026. This branch adds that view to the React overlay and keeps the native wgpu map available. It does not change the docked surface, benchmarks, layout lock or snapshot viewer. Review the renderer choice against the SDD before merging.

## Try it

Build both layers as described in [AGENTS.md](../../AGENTS.md). Open a repository in overlay mode. To try the same files every time, use `testdata/fixture-repo`. The browser preview uses a separate mock index.

1. Zoom toward a folder. Switch the label control to Files, then use Files in view to filter visible paths. Select a block or a filename to open the inspector. Use the normal repository search to look outside the viewport.
2. With a file selected, use Ask Atlas at the top of the map and choose Explain this file. Choose a symbol to inspect the corresponding source line. Try History or paste a stack trace into Debug.
3. Open Flows and choose two indexed files. The arrows describe dependency direction. Atlas checks the reverse direction when no forward path exists. Follow the steps or play the path. Closing the panel pauses playback. In the search mock, trace `Cargo.toml` to `.github/workflows/ci.yml` and swap the endpoints to try a long cycle.
4. Pin a note and export the investigation from Share. Notes are in memory for this session. JSON exports can include repository paths and note text. Review them before sharing.
5. Use Native map for the original map and Block map to return.

## Check it against Atlas itself

From the repository root on Windows, run `target\release\atlas-app.exe . --layout overlay`. To try a different repository, open the executable again and drop the repository folder on the opening screen, or pass its path in place of the dot.

- Find `crates/atlas-index/src/cold.rs` and open Connections. Once link resolution finishes, the imports should include `crates/atlas-index/src/nodes.rs`. This should work on a cold open, before any file is saved. Link queries must use the latest graph even if the inspector still owns the original symbol lookup.
- Trace those two files in Flows. The result should run from `cold.rs` to `nodes.rs`. Select `nodes.rs` and ask “What depends on this?” to check the reverse lookup.
- Zoom into a file and save an ordinary source change. When the index refreshes, the map should keep its position relative to the nearest surviving file. Fit map returns to the overview.

## Windows verification on 18 December 2026

On a Windows x64 development machine, the optimized executable opened `crates/atlas-index` cold with 75 files. Before any edits, `src/cold.rs` showed 33 symbols and four imported files. Flows played the two-stop path to `src/nodes.rs`. Asking for its direct dependants returned five files including `src/cold.rs`. Starting without arguments and choosing Atlas from Recent repositories opened the 1,578-file working tree. These are local observations, not milestone performance results.

## Data and limits

- The block view requests a bounded ranked-file frame from the local index. Other callers retain their original limits. The view places the largest 65,536 files by line count at most, with the count shown in the footer. The 3D positions are specific to this view and can change when the file set changes. They are independent of the native layout lock.
- Ask Atlas uses local commands, deterministic prompt matching and indexed evidence. There is no model connection. The prototype's scripted conversations and simulated integrations are demo material. History, symbols and paths depend on what the index contains.
- Flows follows one shortest indexed path between two files. It excludes Possible edges and cannot establish runtime order. [Issue #623](https://github.com/jon-kloss/Atlas/issues/623) covers exploring callers and methods without a known destination.
- The browser preview and the Windows build exercise different data sources. Browser tests alone do not verify native indexing, WebView rendering, native shutdown or the performance gates.
