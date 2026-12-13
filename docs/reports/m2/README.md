# Run sheet for the M1 Mac: M2 back-end rows (story #317)

These rows are judged on Jon's M1 Mac (decision 0001) and were measured only in a Linux container (`back-end.md`). Nothing here has been run on a Mac. Run each block from the repository root of a checkout of `main` after this story. Host label `m1-mac`; reports hold no host name or paths. Cargo builds the first time; each command after that is quick except where said.

1. Fetch the test repositories at the default history depth, into a folder outside the checkout.

```
cargo run --release -p atlas-testrepos -- fetch excalidraw django tokio ripgrep --dir $HOME/atlas-test-repos
```

2. Cold index with links on django (index time, stage split, sizes). The JSON goes to the terminal; the numbers to copy are `ms`, `links.ms`, `index_bytes`, `index_bytes_without_parse_cache` and `source_bytes`.

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/django --links --json --quiet --rebuild --cache-dir $HOME/atlas-m2-cache/django
```

3. The same on excalidraw.

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/excalidraw --links --json --quiet --rebuild --cache-dir $HOME/atlas-m2-cache/excalidraw
```

4. Golden snapshot check on all four (exit 0 and `match` for each; the digests must equal the ones committed in `testdata/golden/*.summary.toml`, which were written on Linux).

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/ripgrep --links --check-golden ripgrep --cache-dir $HOME/atlas-m2-cache/ripgrep
```

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/tokio --links --check-golden tokio --cache-dir $HOME/atlas-m2-cache/tokio
```

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/excalidraw --links --check-golden excalidraw --cache-dir $HOME/atlas-m2-cache/excalidraw
```

```
cargo run --release -p atlas-cli -- index $HOME/atlas-test-repos/django --links --check-golden django --cache-dir $HOME/atlas-m2-cache/django
```

5. Blast radius benchmark, synthetic 100,000-file graph, depth 3. The gate row is `high_in_degree.p99_ms` against 100 ms. The report lands in `docs/reports/m2/m1-mac/m1-mac-blast-radius.json`.

```
cargo run --release -p atlas-bench -- blast-radius --host-label m1-mac --out docs/reports/m2/m1-mac
```

6. Links determinism on ripgrep and django. The report lands in `docs/reports/m2/m1-mac/m1-mac-links-determinism-<repo>.json`. Compare `dump_blake3` with the same field in `docs/reports/m2/links-determinism/cloud-linux-links-determinism-<repo>.json` (and with the golden `digest`): equal means the same graph on both systems; different is a determinism bug, report it with the first differing file from `testdata/golden/<repo>.files.txt`.

```
cargo run --release -p atlas-bench -- links-determinism --host-label m1-mac --repo $HOME/atlas-test-repos/ripgrep --threads-a 1 --threads-b 4 --out docs/reports/m2/m1-mac
```

```
cargo run --release -p atlas-bench -- links-determinism --host-label m1-mac --repo $HOME/atlas-test-repos/django --threads-a 1 --threads-b 4 --out docs/reports/m2/m1-mac
```

7. Save and branch-switch timings with links (the output is on the terminal: medians and p95 per size; the 150 ms and 3 s rows).

```
cargo test --release -p atlas-index --test links_update measure_link_updates -- --ignored --nocapture
```

```
cargo test --release -p atlas-index --test links_update measure_branch_switch_with_links -- --ignored --nocapture
```

8. Accuracy is machine independent and was measured in the container (`accuracy/`); it needs the SCIP index files, which are not in the repository. Do not run it on the Mac unless the index files are at hand; the procedure is `docs/research/scip-indexes.md` and `accuracy/README.md`.

Send the terminal output of 2, 3 and 7, and the report files of 5 and 6, to the orchestrator. The verdict against the gate is the orchestrator's.
