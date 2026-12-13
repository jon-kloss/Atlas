# Briefing and first-tour data (#366)

Output of `atlas_index::briefing::briefing` for two test repositories, and its cost on synthetic graphs. Measured in a Linux cloud container, Intel Xeon at 2.10 GHz, 4 cores, release build. Not a gate number.

## Files

| File | Repository | Commit | Index |
| --- | --- | --- | --- |
| `ripgrep.json` | ripgrep | 669cb4c755db20b26c3af3d923c042ae224c7496 (16.0.0) | cold, links, history (no blame), fetched at depth 2500 |
| `tokio.json` | tokio | b53b2001ed2ccfd9b87e32a0c6da1a1eebdc80b8 (tokio-1.54.1) | the same |

Both are the same bytes at 1 and 4 index threads. The history rows depend on the fetch depth: a deeper fetch changes the who-to-ask counts. No author names or emails are in either file: the briefing never reads the `author` table, and who-to-ask rows are counts.

To regenerate:

```
cargo run --release -p atlas-testrepos -- fetch ripgrep tokio
```

```
cargo run --release -p atlas-index --example briefing -- "$ATLAS_TEST_REPOS/ripgrep" --links --history --out docs/reports/m2/briefing/ripgrep.json
```

```
cargo run --release -p atlas-index --example briefing -- "$ATLAS_TEST_REPOS/tokio" --links --history --out docs/reports/m2/briefing/tokio.json
```

The fixture golden is `testdata/golden/fixture-repo-briefing.json`, checked by `cargo test -p atlas-index --test briefing` (`ATLAS_BLESS=1` rewrites it).

## What the short form says

**ripgrep**

- What this is (quote from `README.md` lines 3 to 9): "ripgrep is a line-oriented search tool that recursively searches the current directory for a regex pattern. …"
- 231 files in 11 crates. Most code files are Rust (100%).
- The rg program starts in crates/core/main.rs ([[bin]] path in Cargo.toml).

**tokio**

- What this is (quote from `README.md`): "A runtime for writing reliable, asynchronous, and slim applications with the Rust programming language. It is:"
- 886 files in 12 crates. Most code files are Rust (100%).
- The tokio library starts in tokio/src/lib.rs ([lib] in tokio/Cargo.toml), then tokio-util and tokio-stream. Test, example, benchmark and fuzz targets rank after the others, so tokio's test programs are not its front door.

## Time

| Input | Time |
| --- | --- |
| ripgrep store (231 files, 12,641 edges, history) | 7 to 11 ms |
| tokio store (886 files, 31,772 edges, history) | 29 to 31 ms |
| synthetic 100,000 files (no files to read, no history) | 82 ms median of 3 (64 to 84) |
| synthetic 1,000,000 files | 1,334 ms median of 3 (1,286 to 1,447) |

Store times include loading the graph from SQLite and reading the README and manifests. Synthetic times are `build_briefing` on `atlas_graph::synth::synth_graph(files, 1)`; about a third of the 1,000,000-file time is reach and the file cycles, the rest is the path index, the parent chains and file counts. The graph part is `atlas_graph::query::overview`, which builds for wasm32; the text, the manifests and the README are `atlas-index`'s part. Command:

```
cargo test --release -p atlas-index --test briefing measure_synthetic -- --ignored --nocapture
```

## Known limits

- The front door comes from manifests (`[[bin]]`, `src/main.rs`, `[lib]`, `"bin"`, `"main"`, `[project.scripts]`, `main.go`) until entry points exist (M3).
- "One path through" is the front door's direct dependencies until flows exist (M3).
- "The outside world" ranks packages by the number of units whose manifest declares them, until docks exist (open question Q9). Packages that share a name with a unit of the repository are left out as local.
- Purpose lines use the manifest description, then the first sentence of a README in the unit's folder, then the unit's language, kind and size; archetypes (SDD 5.2) are not detected yet.
- The README and the manifests are read from the indexed folder when the briefing is built, because the store holds no file text.
- "Parts of the repository" (who to ask, one path through, loops across parts) are each file's nearest unit; when that is a unit at the repository root, the first folder below the root. ripgrep's root unit is one such part, holding its root files.
- A boundary counts nested units for the units that hold them, and leaves out pairs where one unit holds the other, so "nothing in X depends on Y" holds for every file at or under X.
