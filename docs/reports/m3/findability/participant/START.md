# Find six things in Atlas

You’ll try two views of a code map on two projects. We’re testing how easy
the map is to read. You can skip any task or stop at any time.

**Keep the cards closed.** Turn off file previews. You need your assigned
sheet, the supplied Atlas app and project folders, a text editor and a stopwatch.
Keep this page beside the app.

## 1. Choose your two projects

1. Open the sheet for your ID (P1 through P5). Copy `RESULT.toml` to a working
   folder and name the copy after your ID, for example `P2.toml`. Use only
   your assigned ID in `participant`. Enter today’s date as `"YYYY-MM-DD"`.
2. Are you a working developer taking this study for the first time? If yes,
   set `developer = true`. Otherwise stop here.
3. Have you written, reviewed or debugged code in **ripgrep**, **tokio**,
   **excalidraw** or **django**? List every yes in `familiar_with`, for
   example `["tokio", "django"]` or `[]` for none. In `knows_languages` list
   any of `"Rust"`, `"TypeScript"` and `"Python"` you know in the same way.
   Language knowledge is fine.
4. Use the primary project in each block unless it’s on your familiarity
   list. In that case use its substitute for all three cards in the same
   view. If both choices in either block are familiar, stop here.

## 2. Check the app before opening a card

- Match the supplied build ID to your bundle and copy its full 40-character
  commit into `atlas_commit`. Match both folder revisions on the supplied
  list to your sheet. If anything is missing or different, stop.
- Launch the bundled app without a project. At **Drop a folder**, drag
  only the practice folder into the window. No build, server, project
  setup or scripts are needed. Never run the projects.
- Once indexing finishes, choose **Native map** if the block view opens.
  Skip the tour and close introductions. Click in the map and press **2**
  to switch between the angled 3D view and flat 2D view. Verify both work.
- Take up to 60 seconds on the practice folder. Drag to move, scroll to
  zoom and right-drag to turn in 3D. Districts contain folders and each
  building represents a file. Try the breadcrumb, minimap, zoom levels and
  Structure and Size lenses. Click a file or folder and check its name in
  the inspector. Select a symbol from a file’s symbol list.
- If the app or controls fail, stop. Otherwise set `preflight = true`.
  If you stop before timing begins, leave your ID only in the supplied
  local return folder as an empty file named after it, e.g. `P2.stopped`.

## 3. Run the blocks in sheet order

**Before each block**, quit Atlas completely and relaunch the bundled app
without a project. At **Drop a folder**, drag in just the chosen project.
Atlas ignores folder drops while another project is open. Wait for indexing,
check the project name, switch to **Native map** if needed and use **2**
if you need to change to the assigned view. Keep that view for the whole
block. Use the map and inspector as in practice. Skip tours and briefings.
No search, Ask, filters, external tools for finding code or help from
another person.

Before **each card**, clear the selection with Escape, choose Structure
and return to the whole project using the first available zoom level.
Wait for the map to settle. Don’t explore yet.

1. Open just the next listed file in `cards`. Read it aloud once and
   **start the stopwatch on the last word**. You can reread it while timing.
   Keep the clock running through wrong turns.
2. **Stop** when the inspector header shows the requested selection with
   the right name and kind in the requested place. For a symbol select
   the symbol itself. Stop at 180 seconds even if still looking.
3. Fill the corresponding `[[attempt]]` in your copy. Use `"3d"` or `"2d"`
   for `mode` and the card filename without `.txt` for `target`. Use the table
   below. Replace numeric placeholders including their quotes with whole
   numbers. In `wrong_selections`, count selections you believed were the
   answer but proved wrong, including zero if none. Omit that line if
   skipped and unknown.

| What happened | outcome | seconds |
| --- | --- | --- |
| Correct by 180 seconds | `"found"` | Round up to whole seconds, minimum 1 |
| Still looking at 180 seconds | `"timeout"` | `180` |
| Skipped, interrupted or timing lost | `"skipped"` | Delete the seconds line |

Close the card. Reset before the next one. After three cards quit Atlas
and repeat for the second block. Don’t retry. If you stop early, mark all
remaining rows skipped using their filenames without opening those cards.

## 4. Return the file locally

Check the six rows in order. Remove all placeholders. Keep names, contact
details, machine names, paths, screenshots and comments out of your copy.
Save and close it, then place only your ID’s TOML file in the supplied
local return folder. Don’t overwrite a previous return. Nothing needs to
be uploaded.

After returning it, you can separately jot down what you think happens
along one flow, where you lost track and what helped. Leave out identifying
details. Keep these optional notes outside the timing file and return folder.
