# Teaching task kit

Decision 0040 (question 4) adds teaching tasks to the test kit: does a newcomer come away knowing the parts of a repository and where to work, without being told? Decision 0039 adds that every feature should teach the repository; these tasks are how that is measured. The tasks come from `docs/research/teaching-big-picture.md` section 5.

**Recorded from the end of M2, when the short briefing and the tour exist. There is no pass rule yet:** it is set after the first five results, and the gate is at M6 (decision 0040). Nothing here is a gate row.

## Why this folder and not the M1 kit

The M1 findability kit in `docs/reports/m1/findability/` is read by `atlas-bench gate --milestone m1`. The teaching tasks live in this sibling folder so the M1 kit, its check and the M1 gate page stay exactly as they were. The two kits share the test repositories, the pins and the participant rules, not their files.

| File | What it is |
| --- | --- |
| `tasks.toml` | Time limits, the matched pairs, one task set per test repository with its five tasks and answer keys, and the order for P1 to P5 |
| `sheets/P1.md` to `P5.md` | One printable facilitator sheet per participant, order already counterbalanced |
| `results/TEMPLATE.toml` | The results form; one filled copy per participant, `results/P1.toml` and so on |

## The five tasks

Each block runs them in this order, on one repository. `recall` comes before `predict` because the predict prompt names two parts of the key; asked first, it would hand those parts to the recall sketch. No prompt may name a part that a later task scores (explain and recall score parts), and the check refuses one that does. Recall is still the last task that scores memory, after every task that shows the repository again.

| Kind | What the participant does | Limit | What is recorded | Scored against |
| --- | --- | --- | --- | --- |
| `explain` | With the screen hidden, writes down the main parts and what each does | 5 min | The part ids the facilitator credits | The set's `part` list: 6 parts, each from the repository's own documents |
| `front-door` | Shows the file where the program starts | 3 min | The file shown, seconds | The `front-door.answer` files |
| `where-to-change` | Names the folder they would change first for a described change | 3 min | The folder named (or a file in it), seconds | The `where-to-change.answer` folders |
| `recall` | At the end of the block, with the screen hidden, sketches the main parts as boxes and draws a line between two parts when one uses the other | 5 min | The part ids drawn, the lines drawn | The `part` and `link` lists |
| `predict` | Says yes or no: does one part use another, directly or indirectly? | 2 min | The answer, seconds | `predict.answer` |

**Answer keys.** Every key item names the file in the repository it came from at the pinned commit (`source`) and a line of that file (`quote`, one line of at most 160 characters, never text at length); a "no" in `predict` is backed by a quote that must be absent (`absent = true`). The check below confirms each one against the fetched repository, so a key cannot drift from the code at the pin. Parts come from the repository's own words: ripgrep's crate descriptions and `crates/core/README.md`, tokio's crate documentation in `tokio/src/lib.rs`, excalidraw's `README.md` and package descriptions, and django's `docs/index.txt`.

**Recall lines, not neighbours on the map.** The research proposed scoring "correct neighbours against the layout". The control has no map, and the layout is not a document of the repository, so a line counts when the key's `link` list says one part uses the other (cited from manifests or imports), in either direction. Where the boxes were placed is not scored. With Atlas only, the facilitator also records which boxes the participant placed next to each other (`recall_neighbours`), as information on whether the map's geography stuck; it is not scored and not compared with the control. A photo of the sketch may be kept off the repository.

**The check scores; the facilitator records.** The facilitator writes down what the participant showed or said. The check works out whether it matches the key, so the scoring is the same for every session.

## Conditions and order

- **Atlas**: the repository open in Atlas, starting at the whole-city view. The briefing and the tour are offered as the build offers them; the participant may take or skip the tour.
- **Control**: the same repository open in the participant's own editor, with its README. Atlas stays closed.
- **Matched pairs.** Each participant does one repository of a pair with Atlas and the other in the control: `ripgrep` and `tokio` (both Rust workspaces), or `excalidraw` and `django` (both large applications). **Limit of the comparison:** excalidraw and django differ in language (TypeScript and Python), kind (a drawing app and a web framework) and size, so the second pair is matched less well than the first. Each results file records its `pair`, so results can be read per pair and the rust pair can be read alone.
- **Counterbalanced.** Atlas goes first for P1, P3 and P5 and the control for P2 and P4, and every repository is run in both conditions across the five (the `Order:` line on each sheet).
- **Substitutes.** A participant who has worked in either repository of their pair does the other pair, same positions, same conditions, same order. One who has worked in a repository of both pairs cannot take that slot.
- **Recorded variables** (from the research): AI on or off, the tour taken or skipped (or "not available" while the build has no tour), and the seconds spent looking before the first task (at most 5 minutes).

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

3. Check the kit against them (the path is where `atlas-testrepos` fetches on macOS when `ATLAS_TEST_REPOS` is not set); it prints "0 of 5 participants recorded" before the first session:

   ```sh
   cargo run --release -p atlas-bench -- teaching check --repos ~/Library/Caches/atlas-test-repos
   ```

4. Open each repository in Atlas once so sessions start warm, as in step 4 of `docs/reports/m1/findability/README.md`.

5. Run one block yourself in each condition first. If a task cannot be done with the build, file a bug report; do not change the task to fit.

### With each participant

6. **Screening.** Ask: "Have you ever worked in the code of ripgrep, excalidraw, tokio or django: written, reviewed or debugged it?" Record each yes in `familiar_with`. Ask which of Rust, TypeScript and Python they know; record that in `knows_languages`. Someone who took part in the M1 findability test has seen ripgrep and excalidraw in Atlas: record that in the notes.
7. **Substitutes.** If they have worked in either repository of the sheet's pair, tick the box and use the substitute pair.
8. **Each block.** Set up the condition the sheet names. Read aloud: "You have up to five minutes to get to know this project. Say 'ready' when you want to start the questions." Start timing; stop at "ready" or at 5 minutes. Write the seconds down as `orientation_seconds`. Note whether an AI assistant was available (`ai`) and, with Atlas, whether the participant took the tour (`tour`; "not available" when the build has none).
9. **Each task.** Read the prompt aloud exactly as printed, in the order printed. Start timing on the last word.
   - `explain`: hide the screen (close the lid or turn the display away). The participant writes for at most 5 minutes. Credit a part when the participant names it or its job in words the key's `accept` list or `does` line would recognise. Write the part ids.
   - `front-door` and `where-to-change`: the screen is back. The participant shows the file or names the folder, in Atlas by selecting it, in the control by opening it or naming its path. Stop the timer when they say "this one"; write the path relative to the repository root. At the limit, write nothing and the limit as seconds.
   - `recall`: hide the screen again. The participant sketches boxes and lines on paper for at most 5 minutes. Write the part ids of the boxes that match key parts and the pairs of ids each line joins (exactly two ids per line). With Atlas, also write the pairs of boxes drawn next to each other.
   - `predict`: the screen is back. They answer yes or no. They may look. Write the answer and the seconds; nothing at the limit.
10. **What you may say.** Repeat a prompt word for word, say "time" at the limit, and for `explain` and `recall` "anything else?" once. You may not point, name a part, explain a control beyond what the build itself shows, or say whether an answer is right.

### After each participant

11. Copy `results/TEMPLATE.toml` to `results/P1.toml` (the sheet's number) and fill it from the sheet. Set `pair` to the pair run (the sheet's, or its substitute), `host_label` to the label of the Mac (`m1-mac`) and `atlas_commit` to the commit from step 1.
12. Check it:

    ```sh
    cargo run --release -p atlas-bench -- teaching check --repos ~/Library/Caches/atlas-test-repos
    ```

    It checks: participant numbers P1 to P5 only and the file named after the participant, two blocks with the sets and conditions of the sheet (or the substitute pair), the recorded variables, seconds within each limit, part ids and lines from the key, and, with `--repos`, every answer key item at the pinned commit. It prints how many of the five are recorded and, per condition, the totals against the key.
13. Commit the results file. Keep the written answers and sketches off the repository if they carry anything beyond the participant number.

## People

The participants are working developers Jon recruits, none of whom has contributed to the task repositories. The repository holds participant numbers only: no names, e-mail addresses or employers, in results or in notes.

## What the check does not do

- It does not judge anything: there is no pass rule and no gate row until Jon sets one after the first five results (decision 0040).
- Quotes and symbols are found by plain text search in the files at the pinned commit, not through Atlas's index. A "no" quote under a folder is searched in every file under it.
- The "prompt gives away the answer" check is light: it refuses a prompt that names the answer's last path part or a file's name without extension as a word, not a near word ("field" for `fields`). Read new prompts with that in mind.
- It refuses a `note` (or `knows_languages`) that holds something shaped like an e-mail address, without printing it. It cannot see names, employers or other personal details, so it cannot find a name written into a `note`: read the notes before committing.
- It cannot judge whether the facilitator credited an `explain` part fairly.
- The giveaway check also refuses a prompt that names, as a word, the id of a part scored in a later task (the last part of an id such as `@scope/name` counts too). It does not catch a description of the part in other words.
