# Code panel editing: hand check (story #144)

SDD 13.1: the Code tab edits with undo, several cursors, bracket matching and indentation; search and replace within the file; a dot on an unsaved tab; closing asks to save or discard; a file changed on disk offers reload, keep mine or compare and is never overwritten silently; saving writes the text exactly as edited. SDD 19: the map reflects a save within 150 ms.

## What the Linux container checked

- Editing, saving and every prompt in the web layer: `pnpm --dir ui test` (DOM tests against the mock backend) and `pnpm --dir ui e2e` (`ui/e2e/code-edit.spec.ts`, Chromium under the shell's content security policy).
- Byte-exact saves through the real `save_file` command for a byte-order mark, `\r\n`, mixed and `\r` endings and no final newline: `cargo test -p atlas-app --lib editor_output_saves_exactly` (cases in `ui/src/code/save-fixture.json`, the editor side checked by `ui/src/code/save.test.ts`).
- The close handshake through the real commands on Tauri's mock runtime: `cargo test -p atlas-app --lib close_handshake`.

Nothing below was checked in the container: there is no GPU, no display and no macOS.

## Keys in the code panel

| Key | Does |
| --- | --- |
| Cmd+S | Save the file (only inside the code panel) |
| Cmd+Z, Cmd+Shift+Z | Undo, redo |
| Cmd+click | Add a cursor |
| Option+drag | Rectangular selection |
| Cmd+F | Find and replace in the file |
| Tab | Moves focus until you type in the editor; then indents. Esc then Tab moves focus out |

## Steps for Jon (Mac)

Fetch ripgrep once and copy it, so the check never edits the pinned checkout:

```
cargo run --release -p atlas-testrepos -- fetch ripgrep
```

```
rm -rf /tmp/atlas-edit-ripgrep && cp -R ~/Library/Caches/atlas-test-repos/ripgrep /tmp/atlas-edit-ripgrep
```

In one terminal:

```
pnpm --dir ui dev
```

In another:

```
cargo run --release -p atlas-app -- /tmp/atlas-edit-ripgrep
```

1. Select a file (for example `crates/core/main.rs`), open the Code tab. Type a few lines while the map moves behind the panel (drag the map, or let a flight run): typing keeps up, no dropped or late characters.
2. Undo and redo; Cmd+click to add a second cursor and type; Option+drag a rectangle and type; put the cursor next to a bracket and see its match marked; press Enter at the end of an indented line: the new line keeps the indentation.
3. Cmd+F: find a word, replace one and replace all.
4. The tab shows a dot while there are unsaved edits; undo back to the saved text and the dot goes.
5. Cmd+S: the dot goes, "Saved." shows, no system save dialog opens. In a terminal, `git -C /tmp/atlas-edit-ripgrep diff` shows only your edit (line endings and the final newline unchanged).
6. The building's glow for unsaved edits: not drawn in M1 (the scene has no story for it yet; Rust keeps the list, `unsaved` in the snapshot). Note what you see.
7. After a save, the building updates (a line `atlas update: ...` prints in the app's terminal). Note `watch_to_index_ms + index_ms + apply_ms` of that line against 150 ms, or run the timing below.
8. Edit the file without saving. From a terminal change it on disk: `echo '// elsewhere' >> /tmp/atlas-edit-ripgrep/crates/core/main.rs`. A bar offers Reload, Keep mine and Compare; nothing changes until you choose. Compare shows the disk text on the left (read-only) and yours on the right. Try each choice once (repeat the terminal command to get the bar back). After Reload, Cmd+Z brings your edits back.
9. With no edits in the tab, change the file from the terminal again: the tab reloads by itself and says so.
10. Delete the file from the terminal: the tab says it was deleted; Cmd+S writes it back.
11. With unsaved edits, click the tab's close button: Save, Discard and Cancel. Cancel and Esc keep the tab.
12. With unsaved edits, press Cmd+W, then Cmd+Q, then click the window's close button: each asks Save all, Discard all or Cancel; Cancel keeps the window and the edits; Save all saves and closes.
13. Open 21 files with one of them unsaved: the unsaved tab is never closed to make room.

Timing of a save through the code panel's own save command to the map (headless, no frame presented):

```
cargo run --release -p atlas-app --example live_update -- /tmp/atlas-edit-ripgrep --file crates/core/main.rs --via-save
```

## Results

| Date | Machine | Steps 1 to 13 | Save to map (median, p95) | Notes |
| --- | --- | --- | --- | --- |
| | | | | |

Windows: builds in CI; behaviour not verified (decision 0024).
