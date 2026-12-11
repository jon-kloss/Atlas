# M0 benchmark reports

One JSON file per suite per machine, produced by `atlas-bench` (decision 0015).

## Run

```
cargo run --release -p atlas-bench -- <suite> --host-label <label> [--out <dir>]
```

- `<suite>` is a registered suite. `selftest` proves the harness works and is the only one until the real suites land (`frame`, `index`, `input`, `shell-frame`).
- `--host-label` is required: 1 to 32 characters from `a-z`, `0-9` and `-`. Pick a label for the machine, such as `m1-mac` or `win-6700xt`. **Never the real hostname.**
- `--out` defaults to this folder (`docs/reports/m0`) when run inside the workspace, otherwise the current folder.

## File names

`<host-label>-<suite>.json`, for example `m1-mac-frame.json`. Running the same suite on the same label overwrites the file.

## Contents

The schema lives in `crates/atlas-bench/src/report.rs` (`schema_version` 2; version 1 files still read, with no error bounds): commit, suite, host label, start time (UTC), OS, CPU, cores and memory, optional GPU and surface facts, suite parameters, measurements (value, unit, optional budget, optional statistics, verdict, optional error bound) and notes. Percentiles use the nearest-rank method. Verdicts are `pass`, `fail`, `no_budget` and, since version 2, `inconclusive`: a value whose error bound straddles the limit (#12).

## Exit code

`0` whenever the suite ran and the file was written, even if a measurement is `fail` (CI never gates on timing in M0, decision 0011). Check the printed `PASS`/`FAIL` lines or the `verdict` fields before committing a report. The commit hash comes from the build; a dirty working tree is not flagged.

## Rule

Reports contain **no hostname, user name or path under a home folder**. Read a report before committing it. Timings from CI (`ci-selftest.json`, uploaded as a workflow artifact) are smoke tests and are never gate numbers (decision 0011).

## `index` suite (M0 gate: parse a 100,000-file repository)

Walks, hashes, parses with tree-sitter and runs one symbol query per parsed file (decision 0005). Pass: `index_total_s` under 45 s, cold, on each reference machine. The 45 s budget is applied **only** when the repository is a checkout root at the pinned `linux` commit; any other repository gets no verdict. `budget_share` is the total divided by 45, so later stages can see how much room is left.

### Steps for Jon

1. Fetch the pinned repository outside the repo (story #4):
   `cargo run --release -p atlas-testrepos -- fetch linux`
   It prints the folder (default: the OS cache folder, or `$ATLAS_TEST_REPOS`). On macOS and Windows some file names collide by case; the walk then sees a few files fewer than the 96,076 seen on Linux.
2. **Cold run.** Empty the file cache first, then run once with `--cold`:
   - macOS: `sudo purge`
   - Windows: reboot, then run before opening anything else.
   - Linux: `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches`

   `cargo run --release -p atlas-bench -- index --host-label <label> --repo <path-to-linux> --cold`
   writes `<label>-index-cold.json`.
3. **Warm run** straight after, without `--cold`: writes `<label>-index-warm.json`.
4. **Scaling:** `... --threads 1 --run-id warm-1t` writes `<label>-index-warm-1t.json`.

`--cold` is a declaration. The harness cannot check the cache state. `--run-id` sets the part after the suite name (default `cold` or `warm`); the same id overwrites the file. Default threads: cores minus one (SDD 18.6).

### What is in the report

Parameters: the repository folder's base name only, its `git rev-parse HEAD`, thread count, cold flag, run id, file and byte counts. Measurements: `index_total_s`, `walk_hash_s`, `parse_s`, `budget_share`, `files` (walk entries: includes symlinks and unreadable files), `files_parsed`, `files_skipped` (no grammar in M0: C++ and other languages; over 2 MB; symlinks), `bytes`, `bytes_parsed`, `symbols`, `mb_per_s` (parsed bytes over `parse_s`), `files_with_errors` (the tree has error nodes; the file still yields the symbols that parsed), `parse_timeouts` (5 s per file limit), `read_errors`, `walk_errors`. No file content, file name or full path is written.

## `input` suite (M0 gate: forwarded input within 4 ms)

Runs inside the shell, not in `atlas-bench`, because it needs the webview: `atlas-app --bench input --host-label <label>` writes `<label>-input.json`. Steps, options, what the report holds and what to check by hand: [`input-run.md`](input-run.md).
