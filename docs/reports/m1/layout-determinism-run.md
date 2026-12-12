# Layout determinism run (story #95, SDD 23.1 and 23.3)

Two cold index runs of one pinned repository, each in its own empty cache folder and at a different thread count, must give byte-identical personal lock files. The report holds the BLAKE3 hash of the lock (`params.lock_blake3`), so a Mac report and a Linux report on the same commit can be compared: equal hashes are the cross-system evidence. The command exits non-zero when the two locks differ.

Fetch the repositories (outside the repo):

```
cargo run --release -p atlas-testrepos -- fetch ripgrep tokio excalidraw django bevy
```

Run on each one (replace `<label>` with `m1-mac` on the Mac; the folder is where the fetch printed `target folder`):

```
cargo run --release -p atlas-bench -- layout-determinism --host-label m1-mac --repo ~/Library/Caches/atlas-test-repos/ripgrep --out docs/reports/m1
```

Repeat for `tokio`, `excalidraw`, `django` and `bevy`. Each run overwrites `<label>-layout-determinism.json`, so rename the file after each run to `<label>-layout-determinism-<repo>.json`. Options: `--threads-a N` (default 1), `--threads-b M` (default cores minus one, at least 2).

The run refuses a repository with a shared `.atlas/layout.lock`. A test-only switch, `ATLAS_LAYOUT_DETERMINISM_PERTURB=1`, moves one plot in run B to prove the check fails.

Cross-system check: the `lock_blake3` of each repository must be equal in the Linux and Mac reports. Windows is deferred (decision 0024) and is reported as missing.

Reports in this folder named `cloud-linux-*` come from the cloud container (4-core Intel Xeon 2.30 GHz, no GPU), not from Jon's machines.
