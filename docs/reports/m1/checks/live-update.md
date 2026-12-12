# Live updates: hand check (story #141)

SDD 19: "Update after a file save: map reflects it within 150 ms." SDD 13.1: a save goes through the same watcher path as any other change. This check measures that path on a real machine with a window. There is no `--bench update` suite for M1; a real benchmark belongs to the M6 performance epic.

## What the app prints

Each time a change on disk reaches the map, `atlas-app` prints one line on stderr:

```
atlas update: files=N watch_to_index_ms=A index_ms=B apply_ms=C
```

| Field | From | To |
| --- | --- | --- |
| `files` | | paths the watcher batches named (merged batches add up) |
| `watch_to_index_ms` | the watcher delivers its batch (after its own 50 ms window) | the incremental index has written the store and updated the graph |
| `index_ms` | the repository thread takes the change | rules for change, scene input and scene diff built and sent |
| `apply_ms` | the diff is sent | the main thread has applied it; the next frame presents it |

Not in the line: the time from the save to the operating system's change notice, and the watcher's 50 ms window. Both are inside the 150 ms budget. A batch that changes nothing (a touch, a save with the same bytes) prints no line.

## Headless timing (any machine, no window)

`cargo run --release -p atlas-app --example live_update -- <folder> --file <path in the folder> [--saves N] [--cache <dir>]` opens the folder like the app, rewrites the file `N` times (default 50) and prints the time from each write until the change is applied, with the three parts. It writes to the file and puts it back at the end: run it on a copy. It does not include presenting a frame.

Container numbers (Linux cloud container, no GPU; not gate numbers, not a measurement of the budget): see the pull request of #141.

## Steps for Jon (Mac)

Fetch the two repositories once (they land in `~/Library/Caches/atlas-test-repos`):

```
cargo run --release -p atlas-testrepos -- fetch ripgrep django
```

Copy them, so the check never edits the pinned checkouts:

```
cp -R ~/Library/Caches/atlas-test-repos/ripgrep /tmp/atlas-live-ripgrep
```

```
cp -R ~/Library/Caches/atlas-test-repos/django /tmp/atlas-live-django
```

Headless numbers first:

```
cargo run --release -p atlas-app --example live_update -- /tmp/atlas-live-ripgrep --file crates/core/main.rs
```

```
cargo run --release -p atlas-app --example live_update -- /tmp/atlas-live-django --file django/core/handlers/base.py
```

Then the app with a window. In one terminal:

```
pnpm --dir ui dev
```

In another:

```
cargo run --release -p atlas-app -- /tmp/atlas-live-ripgrep
```

When the city is ready, open `/tmp/atlas-live-ripgrep/crates/core/main.rs` in VS Code, add a line and save. Watch its building pulse and change; note the `atlas update:` line in the terminal. Save five times, then add a new file and delete it. Do the same with `/tmp/atlas-live-django` and `django/core/handlers/base.py`.

Report for each repository: the `live_update` summary lines, and the `atlas update:` lines from the app, against 150 ms (pass or fail, with the parts). Say whether the building changed on screen within what felt like the budget.

Windows: not verified (decision 0024).

## When live updates are off

If the watcher cannot start (for example the Linux inotify watch limit, after the polling fallback also failed), the app keeps the last index on screen, the snapshot's `liveUpdates` is `{ on: false, reason }` and the reason is written to `index.log` in the cache folder. Rebuilding the index is the manual refresh and tries live updates again.

## The catch-up line (#273)

The first line after opening may read `atlas catch-up: catch_up_ms= index_ms= apply_ms=`. That is the index catching up with files that changed while Atlas was closed (a walk of the whole folder). It is not a save and does not count against the 150 ms budget. Saves print as `atlas update:`.
