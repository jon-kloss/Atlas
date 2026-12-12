# Golden index snapshots: review (story #85)

SDD 23.3. The graph Atlas builds for each M1 test repository is pinned by a committed snapshot in `testdata/golden/`, and `atlas index <repo> --check-golden <name>` compares a fresh index with it. This report records what was read and checked before the snapshots were committed.

## What a snapshot is

| File | Content | Purpose |
| --- | --- | --- |
| `<name>.summary.toml` | pinned commit, schema and extractor versions, counts, `digest` (BLAKE3 of the full canonical dump) | the one-glance check |
| `<name>.sample.txt` | every dump row of 200 files chosen by a fixed hash of their path (the 200 smallest `blake3("atlas-golden-sample-1" 0x00 path)` values) | a person reads it; a diff shows what changed |
| `<name>.files.txt` | 8 hex characters of digest per path, plus `#meta`, `#alias`, `#edges` groups | names every file whose rows changed, sampled or not |
| `fixture-repo.dump.txt` | the full dump of `testdata/fixture-repo/` (fixture only) | CI compares it byte for byte on Linux, macOS and Windows |

The sample is chosen by hash, not by random draw, so it is the same on every system and does not change when other files are added.

Committed size (`du`, Linux): tokio 508 KB, django 960 KB, excalidraw 200 KB, ripgrep 708 KB, fixture 28 KB; 2.4 MB in all. Most of it is the sample and, for django, the per-path list.

## Commands

```
atlas index <repo> --write-golden <name> [--golden-dir testdata/golden]
atlas index <repo> --check-golden <name> [--golden-dir testdata/golden]
```

`--check-golden` exits 0 on a match and 5 on a mismatch. On a mismatch it prints the first differing summary lines, every differing path, a sample diff and writes the full dump to `target/golden/<name>.dump.txt`. `--write-golden` prints a reminder that the sample must be read before the files are committed.

## Test repositories as checked

Pinned commits are those of `testdata/repos.toml`, fetched with `atlas-testrepos fetch` at history depth 2500 (the manifest default). The dump holds first-commit times, so the digest depends on that depth: a shallower fetch gives a different digest and `--check-golden` then lists many changed paths that are not extraction changes (the summary does not record the depth). `atlas-testrepos` now sets `core.autocrlf=false` in each checkout, so a global setting cannot change file bytes.

| Repository | Files | Units | Symbols | Problem files | Generated / minified / symlink |
| --- | ---: | ---: | ---: | --- | --- |
| tokio | 886 | 12 | 9,583 | 1 no grammar | 0 / 0 / 0 |
| django | 7,016 | 1 | 45,426 | 1,440 no grammar, 3 syntax errors | 2 / 2 / 4 |
| excalidraw | 1,116 | 8 | 3,656 | 88 no grammar, 1 syntax errors | 28 / 0 / 0 |
| ripgrep | 231 | 11 | 3,557 | 51 no grammar | 2 / 0 / 0 |

Case-colliding paths: none in the four repositories (checked with `git ls-files`).

## What was checked

Per repository, for the 200 sampled files, with a script kept outside the repository (it is a throwaway cross-check, not part of the story):

1. Every symbol's name appears on its start line or the next one, and its line range lies inside the file.
2. Every definition-like line in the source (`fn`, `struct`, `enum`, `trait`, `type`, `const`, `static` at line start in Rust; `def`, `class` in Python; top-level `function`, `class`, `interface`, `type`, `enum`, `const` in TypeScript and JavaScript) has a symbol that starts within a few lines, or contains it.
3. The flagged files (generated, minified, symlink, syntax errors) were read against the sources.

Results:

| Repository | Symbols checked | Wrong name or range | Definition-like lines without a symbol |
| --- | ---: | ---: | --- |
| ripgrep | 3,376 | 0 | 18, none a real miss (doc comments, string contents, test-local constants, associated types) |
| tokio | 2,122 | 0 | 151, most real: items inside macro invocations (below) |
| django | 1,718 | 0 | 5, none real (docstring examples; a `def` 14 lines below its decorator, which the symbol range includes) |
| excalidraw | 275 | 0 | 1, an IIFE initialiser (`const __toBinary = (() => ...)()`), by design |

For django, 79 symbols start on a decorator line and the name is on a later line; that is the intended range (it includes the decorators) and not an error.

## Extraction errors found

1. **Rust items inside macro invocations are not extracted** (`pin_project! { pub struct Fuse<T> ... }`, `cfg_net! { pub struct TcpSocket ... }`, `fn` inside `macro_rules!`). Roughly 150 definition-like lines in the tokio sample. Filed as #249; not fixed here, because it needs an SDD 17 decision and would regenerate every Rust snapshot.
2. **Associated types** (`type Error: From<io::Error>;` in a trait) and constants inside function bodies are not symbols. Judged by design; listed in #249 to confirm.

No wrong names, wrong line ranges, wrong kinds or wrong file classification were found in the samples. The syntax-error files are deliberate test inputs (`tests/test_runner_apps/tagged/tests_syntax_error.py`, a template-syntax `.js` in django); the two minified django files are `fa-brands.min.css` and `reset-fonts-grids.css`.

What this review did not do: read all 200 files of each sample line by line. The checks above cover every sampled symbol mechanically; the files were opened where a check disagreed and a spot sample of each was read by eye.

## Determinism

On the Linux session machine, for each of the four repositories: `--check-golden` matches with `--threads 1` and `--threads 8`, twice in a row; after `git gc`; and on a copy of the checkout in another folder. Changing one function name in a scratch copy of ripgrep exits 5 and names `crates/globset/src/glob.rs`.

## Known cross-system differences (not verified)

- **ripgrep** has a directory symlink, `HomebrewFormula -> pkg/brew`, which Atlas follows inside the root (#69), so `pkg/brew` is indexed twice. **django** has four symlinked PNG files. A Windows checkout without symlink privilege holds these as small text files, so the Windows digest of these two repositories can differ from Linux and macOS. This is the expected cause; it is not proven, because Windows is deferred (decision 0024). No per-system digest is recorded until a Windows run shows the difference. tokio and excalidraw have no symlinks.
- macOS and Windows runs of `--check-golden` on the four repositories were not made. The CI fixture (`testdata/fixture-repo/`, no symlinks) is the only cross-system proof until Jon's Mac runs them.
- The fixture is marked `-text` in `.gitattributes`, so its bytes are the same in every checkout.

## After #80 (parse cache)

Merging `main` with #80 changed the store schema version from 1 to 2, which the dump carries as `meta schema_version`. That is the only difference: the `#meta` group and the digest changed in every snapshot, no sample row changed. The snapshots were regenerated after that and a cold run, a warm run (all files from the parse cache) and a `--threads 1` run give the same digest for all four repositories.
