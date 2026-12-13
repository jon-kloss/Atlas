# M1 findability test kit

The M1 gate says: "Five developers each find three named things in an unfamiliar repo" (SDD 23.1). SDD 23.3 and 24 say the test is run in 3D and in 2D. This folder holds everything needed to run it the same way each time (once at M1, five times at M3) and keep the results as files.

**Decision 0042 narrows M1 to one session:** participant P1, run by Jon on the Mac. The five-developer test moves to M3. Results for P2 to P5 stay valid and are shown, but are not required.

## Running it alone

For the M1 session (P1) with no facilitator:

- Jon reads each prompt on the sheet himself, then starts a stopwatch.
- He stops it when the inspector header shows the target's name (the "found" test below), and records the seconds.
- He does not open `tasks.toml` or the answer paths beforehand, and does not look at the answers while running.
- One session on a map its builder knows is weak evidence. The SDD 24 risk "3D is harder to read than 2D" stays open; the gate page says so.

| File | What it is |
| --- | --- |
| `tasks.toml` | Four task sets of three targets each, the time limit and the order for P1 to P5 |
| `sheets/P1.md` to `P5.md` | One printable sheet per participant, order already counterbalanced |
| `results/TEMPLATE.toml` | The results form; one filled copy per participant, `results/P1.toml` and so on |

## Rules that decide the result

- **Pass rule** (decision 0028): the M1 gate passes when participant P1 (one session, decision 0042) finds all three targets in 3D within 3 minutes (180 seconds) per target. The 2D results are recorded and shown beside them; they do not fail the gate. Seconds are recorded so any other rule can be applied later.
- **Found** means: the target is the current selection and the inspector header shows its name. The participant says "found"; the facilitator looks at the header. A file shows its file name, a folder shows its folder name, a symbol shows the symbol's name with the kind "Symbol".
- **Unfamiliar** means the participant has not worked in that repository. Knowing the language is allowed and is recorded (`knows_languages`).
- **Each participant does both modes**, on two different repositories, so the second block is still unfamiliar. Mode order and the repository used in each mode rotate over P1 to P5 (the `Order:` line on each sheet). 3D goes first for P1, P3 and P5; 2D goes first for P2 and P4.
- **Primary repositories:** `ripgrep` (Rust) and `excalidraw` (TypeScript). A participant who has worked in one of them does that block on its substitute instead: `tokio` for ripgrep, `django` for excalidraw.
- **No search.** Search arrives in M2 (SDD 23.1). Every target is reachable with what M1 has: district labels, the breadcrumb and zoom ladder, the minimap, the Structure and Size lenses, and the symbol list in the inspector. No target needs edges, risk markers or history.
- **Platform.** Each session runs at Jon's Mac and the results file records the machine by host label, never its hostname (decision 0015). Windows and Linux sessions are not part of the M1 gate (decisions 0024 and 0017); a session on either is recorded under its own host label and does not count.
- **People.** The five are working developers Jon recruits, none of whom has contributed to the task repositories. The repository holds participant numbers only: no names, e-mail addresses or employers, in results or in notes.

## Each target needs a different M1 aid

| Kind | Skill it needs | How the participant selects it |
| --- | --- | --- |
| File | The Size lens: the prompt says the file is one of the biggest in a named place | Click the building |
| Folder | District labels, the breadcrumb or the minimap | Click the folder's plate |
| Symbol | Reading floors: the prompt names the district or folder, not the file | Select a likely file, then click the symbol's row in the inspector's symbol list |

None of the targets is the biggest file in its repository or the first thing on screen.

## Protocol

### Before the day

1. On the Mac, in the Atlas checkout, get the build the sessions will use:

   ```sh
   git switch main
   ```

   ```sh
   git pull
   ```

   ```sh
   pnpm --dir ui install --frozen-lockfile
   ```

   Write down the commit, it goes in every results file as `atlas_commit`:

   ```sh
   git rev-parse HEAD
   ```

2. Fetch the four task repositories at their pins:

   ```sh
   cargo run --release -p atlas-testrepos -- fetch ripgrep excalidraw tokio django
   ```

3. Check the kit against them (the path is where `atlas-testrepos` fetches on macOS when `ATLAS_TEST_REPOS` is not set) (prints "0 of 1 required participants recorded (decision 0042)" before the first session):

   ```sh
   cargo run --release -p atlas-bench -- findability check --repos ~/Library/Caches/atlas-test-repos
   ```

4. Open each repository once so sessions start warm. Start the web layer in one terminal:

   ```sh
   pnpm --dir ui dev
   ```

   and in a second terminal open each repository in turn, waiting until the map has settled, then quit Atlas:

   ```sh
   cargo run --release -p atlas-app -- ~/Library/Caches/atlas-test-repos/ripgrep
   ```

   ```sh
   cargo run --release -p atlas-app -- ~/Library/Caches/atlas-test-repos/excalidraw
   ```

   ```sh
   cargo run --release -p atlas-app -- ~/Library/Caches/atlas-test-repos/tokio
   ```

   ```sh
   cargo run --release -p atlas-app -- ~/Library/Caches/atlas-test-repos/django
   ```

5. Do one set yourself in both modes first. If a target cannot be found within 3 minutes, stop and file a bug report; do not change the task to fit (#147 is out of scope for app changes).

### With each participant

6. **Screening.** Ask: "Have you ever worked in the code of ripgrep, excalidraw, tokio or django: written, reviewed or debugged it?" Record each yes in `familiar_with`. Ask which of Rust, TypeScript and Python they know; record that in `knows_languages`.
7. **Substitutes.** For a block whose repository they have worked in, tick the box on the sheet and use the substitute set printed under it. If they have worked in both a repository and its substitute, that slot cannot be run with them.
8. **Introduction.** Open Atlas on the Atlas checkout itself, which is not one of the four:

   ```sh
   cargo run --release -p atlas-app -- .
   ```

   Read this aloud, once, and let them try the controls on it for at most 60 seconds. Do not demonstrate anything on the task repositories.

   > This is Atlas. It draws a code repository as a city. Each big plate is a district: a part of the project, like a crate or a package, with its name written on it. Folders are smaller plates inside, and each building is one file. Drag to move, scroll to zoom, and hold the right button to turn the view. The line at the top left says where you are; click any part of it to go there. The small map at the bottom left shows the whole city; drag its frame to move. On the left, Lenses changes what the colours mean: Size shows how big files are. Click a building or a plate to select it; its name appears in the panel on the right. A selected file lists its functions and types there, and you can click one to select it. Press 2 to switch between 3D and 2D. There is no search. I will ask you to find three things in each of two projects. Say "found" when the thing you were asked for is selected.

9. **Each block.** Quit Atlas and start it on the block's repository (the commands in step 4), so every block starts from the whole-city view. If the map opens zoomed in, click the first rung of the zoom ladder before you read the first prompt. Set the mode the sheet says: press 2 once for a 2D block if the map is in 3D, and leave it there for the whole block.
10. **Each target.** Read the prompt aloud exactly as printed, in the order printed. Start timing on the last word. Stop when the participant says "found" and the inspector header shows the target's name, or at 180 seconds. Then select nothing and go back to the whole-city view with the first rung of the zoom ladder before the next prompt.
11. **What you may say.** You may repeat the prompt word for word as often as asked, say "keep going" when they say "found" and the header shows something else, and say "time" at 180 seconds. You may not point, name a district, folder or file the prompt does not name, touch the mouse or keyboard, or explain the controls again beyond repeating the introduction text.
12. **What to write on the sheet.** Found yes or no, seconds (180 when not found), and wrong selections: how many times something else was selected and the participant said "found" or moved on believing it right. Note anything you had to say beyond the script.

### After each participant

13. Copy `results/TEMPLATE.toml` to `results/P1.toml` (the sheet's number) and fill it from the sheet. Use `found = false, seconds = 180` for a target not found. Set `host_label` to the label of the Mac (`m1-mac`) and `atlas_commit` to the commit from step 1.
14. Check the kit and the results:

    ```sh
    cargo run --release -p atlas-bench -- findability check --repos ~/Library/Caches/atlas-test-repos
    ```

    It checks: participant numbers P1 to P5 only and file named after the participant, six attempts, three per mode, every target once, sets and modes as on the sheet (or the substitute for a repository in `familiar_with`), seconds within the limit, and every target present at the pinned commit. It prints whether the one required participant (P1) is recorded, how many extra participants are recorded, and how many found all three in each mode.

15. Commit the results file. Keep paper sheets off the repository if they carry anything beyond the participant number.

## What the check does not do

- It does not judge the gate; the gate report row is #148.
- The symbol check is a text search for the name in the target file at the pinned commit, not a look-up in Atlas's index.
- It cannot see names written into a `note`. Read the notes before committing.
