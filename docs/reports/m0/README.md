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

The schema lives in `crates/atlas-bench/src/report.rs` (`schema_version` 1): commit, suite, host label, start time (UTC), OS, CPU, cores and memory, optional GPU and surface facts, suite parameters, measurements (value, unit, optional budget, optional statistics, verdict) and notes. Percentiles use the nearest-rank method.

## Exit code

`0` whenever the suite ran and the file was written, even if a measurement is `fail` (CI never gates on timing in M0, decision 0011). Check the printed `PASS`/`FAIL` lines or the `verdict` fields before committing a report. The commit hash comes from the build; a dirty working tree is not flagged.

## Rule

Reports contain **no hostname, user name or path under a home folder**. Read a report before committing it. Timings from CI (`ci-selftest.json`, uploaded as a workflow artifact) are smoke tests and are never gate numbers (decision 0011).
