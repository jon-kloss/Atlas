# Golden snapshots

`atlas index <repo> --check-golden <name>` compares a fresh index with the committed snapshot. Format and review rules: `docs/reports/m1/golden-index.md`.

## What the four repository snapshots cover (story #317)

`excalidraw`, `django`, `tokio` and `ripgrep` were written with:

```
atlas index <repo> --links --write-golden <name>
```

and are checked with the same flags (`--check-golden <name>`; without `--links` the check fails, the dump has no edges). One set per repository.

- Covered: files, units, modules, symbols and their metrics; references resolved by the language resolvers into edges and sites (`edges`, `sites` in `summary.toml`); the measure stage (reach, fan-in and fan-out, cycles, hubs, provisional unused marks); text index row count (`text_rows`).
- Not covered: git history rows (churn, authors, blame, changes-with edges; `--history` is not given) and SCIP edges (`--scip` is not given; a SCIP file is an outside input). The first-commit times in the dump come from the cold index and depend on the history depth: fetch at the default depth of `testdata/repos.toml` (2500 for these four) or every path will differ.
- Where to read: `sample.txt` holds every row of 200 files chosen by hash; it holds no edge or site rows. Edges and sites are in the full dump only; their digests are the `#edges` and `#sites` lines of `files.txt`, so a change in any edge shows there and in the `digest` of `summary.toml`. The hand check of edges is in `docs/reports/m2/golden-edge-review.md`.
- The committed `digest` equals `dump_blake3` of `atlas-bench links-determinism` for the same repository, commit and depth.

The workspace tests check `fixture-repo.*` and `fixture-repo-links.dump.txt`. The pinned index workflow checks all four repository snapshots on pull requests matching its path filters.

## Rust test detection (#616)

A file-level `#![cfg(test)]` makes the file a test file. A production file with a `#[cfg(test)]` module stays source and counts as tested when that module contains a test-marked symbol. A `cfg(not(test))` guard excludes the items it covers from test evidence. Atlas recognises these predicates directly and as terms of `all(...)`. It does not evaluate arbitrary build configurations.

Atlas reads macros as written (SDD §21). A `#[test]` function created only by expanding `macro_rules!` contributes no test symbol, even when the invocation is in a `#[cfg(test)]` module. With no other test evidence the file can therefore appear untested.
