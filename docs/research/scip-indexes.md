# SCIP indexes of the test repositories (spike #307)

Date: 2026-12-13. Question: can SCIP indexes of `excalidraw`, `django`, `tokio` and `ripgrep` at their pins be produced, how, how fast, how big, and could CI do it. Answer: all four were produced in one pass each, in a cloud container, in under three minutes each. CI could do it, but see "Recommendation".

Machine for all numbers: cloud container, Intel Xeon 2.1 GHz, 4 cores, 15 GB RAM, Linux, no GPU. One run each (no repeats), warm network, repositories fetched with `atlas-testrepos` at the default history depth. Time is wall time of the indexer alone; dependency installs are listed separately. Peak memory is the largest resident size of the process tree (measured with `getrusage`; `/usr/bin/time` is not installed here).

## Tools

| Language | Tool | Version | Licence | Source |
| --- | --- | --- | --- | --- |
| TypeScript | `@sourcegraph/scip-typescript` | 0.6.2 | Apache-2.0 | npm |
| Python | `@sourcegraph/scip-python` | 0.6.8 | MIT | npm |
| Rust | `rust-analyzer scip` | 1.97.0 (2d8144b 2026-07-07) | MIT OR Apache-2.0 | `rustup component add rust-analyzer` |
| Inspection | `scip` command | v0.10.0-dev, commit 7eaf79d | Apache-2.0 | built from source (below) |

Licences for the two npm tools are from the npm registry; the others are as stated in their repositories and were not rechecked beyond that; the tools are used as programs only, nothing is copied or linked into Atlas.

The `scip` CLI release download (github.com release assets) was refused by the container's proxy (403). `go install` of the module failed (the module's go.mod has a `replace`). Cloning the repository (allowed) and `go build ./cmd/scip` worked. The Go module path is now `github.com/scip-code/scip`, not `github.com/sourcegraph/scip`. `scip stats` and `scip print` were used; the numbers in the inspection table came from a throwaway Go program (not committed) that reads the index with the Go bindings from that clone.

No host had to be added to the network policy. Hosts that were refused: github.com release assets (only needed for the optional `scip` binary).

## What runs third-party code

Atlas never runs code it analyses (SDD 20). This spike is a developer tool outside the product. Which indexers execute or build the target repository:

| Indexer | Needs | Runs target code? |
| --- | --- | --- |
| scip-typescript | the repository's `node_modules` for type resolution (`yarn install`) | Only if install scripts run. Used `--ignore-scripts`; the index is the same. The indexer itself runs the TypeScript compiler on the sources and executes none of them. |
| scip-python | the repository's dependencies in the Python environment | Needs the dependencies importable-by-path; it does not import or run the repository (Pyright-based static analysis). Installed only `asgiref` and `sqlparse` as plain packages; django itself was not installed or built. |
| rust-analyzer scip | `cargo metadata` (network: crates.io index and crate download) | **Yes.** It loads the workspace with build scripts and proc macros enabled: `build.rs` of every dependency and the proc-macro crates are compiled and run. The `scip` subcommand has no flag to turn that off in this version (`--disable-build-scripts` and `--disable-proc-macros` are rejected: "unexpected flag"). |

So Rust indexing executes arbitrary build code from the repository and from its crates.io dependencies. It must run in a throwaway container, never in the Atlas app and never on a developer machine against an untrusted repository. TypeScript and Python indexing can run with no third-party code executed.

## Procedure, per repository

Set up once (a scratch folder outside the Atlas checkout; replace nothing, the commands are literal):

```
mkdir -p "$HOME/scip-work/tools" "$HOME/scip-work/repos" "$HOME/scip-work/out"
```

```
npm install --prefix "$HOME/scip-work/tools" @sourcegraph/scip-typescript@0.6.2 @sourcegraph/scip-python@0.6.8
```

```
cargo run --release -p atlas-testrepos -- fetch excalidraw django tokio ripgrep --dir "$HOME/scip-work/repos"
```

```
rustup component add rust-analyzer rust-src
```

Run the rust-analyzer commands from a folder outside the Atlas checkout (Atlas's `rust-toolchain.toml` pins a toolchain that has no `rust-analyzer` proxy; rustup then fails with "Unknown binary").

### ripgrep (16.0.0, 669cb4c)

```
cd "$HOME/scip-work/repos/ripgrep" && rust-analyzer scip . --output "$HOME/scip-work/out/ripgrep.scip"
```

Time 16.5 s, peak memory 1.2 GB, 8.7 MB (8,731,886 bytes). Cargo fetched dependencies and ran build scripts as part of loading (included in the time; the crate cache was cold).

### tokio (tokio-1.54.1, b53b200)

```
cd "$HOME/scip-work/repos/tokio" && rust-analyzer scip . --output "$HOME/scip-work/out/tokio.scip"
```

Time 44.5 s, peak memory 2.5 GB, 21.8 MB (21,790,741 bytes). Default features only, no `cfg` flags (so `tokio_unstable`, `loom`, io-uring code and other cfg-disabled modules are not indexed: see coverage).

### excalidraw (v0.18.1, a2ec288)

Dependencies first (needs network; `--ignore-scripts` keeps install scripts from running; takes 55 s, 1.1 GB in `node_modules`):

```
cd "$HOME/scip-work/repos/excalidraw" && npx -y yarn@1.22.22 install --frozen-lockfile --ignore-scripts
```

Then the index, from the repository root so the root `tsconfig.json` (which includes `packages` and `excalidraw-app`) is used:

```
cd "$HOME/scip-work/repos/excalidraw" && "$HOME/scip-work/tools/node_modules/.bin/scip-typescript" index --output "$HOME/scip-work/out/excalidraw.scip"
```

Time 15.4 s, peak memory 0.8 GB, 17.1 MB (17,079,730 bytes). What did not work as well: `index --yarn-workspaces` (the obvious flag) took 14.4 s and made 11.7 MB, but covers only workspaces that have their own `tsconfig.json`: 381 of 513 TypeScript files, with all of `excalidraw-app` missing. Use the root run.

### django (6.1.4, 839abf0)

A virtual environment with the two runtime dependencies (plain packages, no django build or install):

```
python3 -m venv "$HOME/scip-work/venv" && "$HOME/scip-work/venv/bin/pip" install asgiref sqlparse
```

```
cd "$HOME/scip-work/repos/django" && PATH="$HOME/scip-work/venv/bin:$PATH" node --max-old-space-size=8192 "$HOME/scip-work/tools/node_modules/.bin/scip-python" index . --project-name django --project-version 6.1.4 --output "$HOME/scip-work/out/django.scip"
```

Time 128.8 s, peak memory 4.8 GB (without the raised heap limit this may fail; not tried), 82.4 MB (82,446,591 bytes). It indexes every `.py` file including `tests/`.

## Inspection

Counts from a program reading each index (throwaway Go program using the SCIP bindings). "Definition share" is occurrences with the Definition role set.

| | ripgrep | tokio | excalidraw (root run) | django |
| --- | --- | --- | --- | --- |
| Indexer | rust-analyzer 1.97.0 | rust-analyzer 1.97.0 | scip-typescript 0.6.2 | scip-python 0.6.8 |
| Source files of that language in git | 105 | 811 | 513 | 2,923 |
| Documents in the index | 103 | 703 | 502 | 2,921 |
| Occurrences | 86,064 | 198,926 | 209,091 | 773,779 |
| Definition share | 18.0% | 16.2% | 15.5% | 21.6% |
| Import role ever set | no (0) | no (0) | no (0) | no (0) |
| Other roles set | none | none | none | ReadAccess on 606,543 (78%) |
| `position_encoding` of documents | UTF8CodeUnitOffsetFromLineStart | UTF8CodeUnitOffsetFromLineStart | UTF16CodeUnitOffsetFromLineStart | unspecified (all 2,921) |
| `enclosing_range` present | 46,708 occurrences | 90,469 | 2,769 | 43,559 |
| Local variable definitions included | yes (9,855 local defs) | yes (21,290) | yes (19,201) | yes (52,205) |
| Local symbol names | `local N`, N restarts per document | same | same | same |
| `SymbolInformation.relationships` | none at all | none | yes: 42 symbols (implementation 56, reference 27, type definition 0) | yes: 11,859 symbols (implementation 12,308) |
| Diagnostics | 0 | 0 | 261 | 0 |
| `SymbolInformation.kind` | filled | filled | filled | unspecified for all |
| `external_symbols` section | empty | empty | empty | 1,464 |

The root excalidraw run is the one in the table; the `--yarn-workspaces` run had 381 documents, 143,737 occurrences.

### Coverage: files missing from each index

- ripgrep: 2 of 105. `fuzz/fuzz_targets/*.rs` and one file in `crates/globset` (not part of the default workspace build).
- tokio: 108 of 811. 82 in `tokio/src` (cfg-disabled modules such as io-uring and `doc/os.rs`), `tests-build/tests`, `tokio-stream/src`, fuzz targets, one in `tokio-util/src`. These are files that the default feature set and `cfg` flags exclude. A harness comparing Atlas edges with this index must expect that files hidden by `cfg` have no ground truth.
- excalidraw: 11 of 513. files under `dev-docs` and `examples` (outside the root tsconfig).
- django: 2 of 2,923 (one in `tests/migrations`, one in `tests/admin_scripts`: test data with deliberately broken syntax).

### Symbol naming

- Global symbols follow `<scheme> <manager> <package> <version> <descriptors>`:
  - TypeScript: `scip-typescript npm @excalidraw/excalidraw 0.18.1 actions/`actionCropEditor.tsx`/label.`. Files are descriptors in backticks. Standard-library types are in package `typescript 6.0.3` with `lib/`lib.es5.d.ts`/Date#`. Third-party types are in their npm package (`@types/react`, `vite`).
  - Python: `scip-python python django 6.1.4 `django.utils.text`/Truncator#`. Standard library is package `python-stdlib` 3.11. Installed dependencies are named by their own package (`asgiref`, `sqlparse`).
  - Rust: `rust-analyzer cargo tokio 1.54.1 sync/mutex/MutexGuard#`. Standard library crates are `core`, `std` and `alloc` with the version being the URL `https://github.com/rust-lang/rust/library/core`. Dependencies carry crate name and version (`ignore 0.4.35`).
- In-repository versus external: compare the package name and version with the repository's own packages (project name and version given to the indexer for Python, the `package.json` or `Cargo.toml` name for the others). Everything else is external. The harness needs a list of the repository's package names; the first token pair after the scheme is enough.
- Local symbols: `local N`, scoped to one document. They are never usable across files.
- Each document starts with a zero-width occurrence (range `[0,0,0]` for TypeScript and Python, the whole file for Rust) that defines the file or module symbol itself. A harness counting definitions must skip or expect it.
- Imports: not marked. An import specifier is a plain reference (role 0) to the imported symbol; the quoted module string (`"./shape"`) is also a reference, to the file symbol. A type-only import (`import type { Id }`) looks the same as a value import. In the Python index, reads have role ReadAccess (8) and definitions use Definition (1); in the others every reference has role 0 and nothing marks reads from writes.
- Python specifics: builtins such as `isinstance` appeared as `local N` symbols in the sample checked (django `query.py`), not as a global symbol. Positions are plain character-or-byte columns; the encoding field is unspecified, so assume UTF-8 bytes for the cases that matter and check on non-ASCII lines.
- Rust specifics: `impl Trait for Type` methods are named `impl#[Circle][Shape]area().`; macros defined with `macro_rules!` have a symbol (`util/double!`). Trait-impl relationships are not recorded (relationships empty), so implementation edges cannot be checked from Rust ground truth.

### Ranges checked against the source

Ten occurrences each from three files per language, comparing the range text with the file (script prints the text under the range): excalidraw `packages/math/angle.ts`, `packages/excalidraw/actions/actionCropEditor.tsx`, `excalidraw-app/data/index.ts`; django `django/utils/text.py`, `django/db/models/query.py`, `django/http/cookie.py`; tokio `tokio/src/sync/mutex.rs`, `tokio/src/time/instant.rs`; ripgrep `crates/core/main.rs`. All matched: lines are 0-based, columns are 0-based, the end is exclusive; a three-element range is one line `[line, start, end]`, a four-element range is `[start_line, start_col, end_line, end_col]`. Only ASCII lines were sampled, so the column unit for non-ASCII text (UTF-16 for TypeScript, UTF-8 bytes for Rust, per the encoding field) was not verified on real text. The python index is silent about its encoding.

## Fixtures

Three tiny projects with their indexes are committed under `testdata/scip-fixtures/{typescript,python,rust}/` (5.7 KB, 6.3 KB, 5.3 KB; 26 to 33 lines of source each; tool versions and commands in the `README.txt` there). `project_root` in each index is rewritten to `file:///fixture`. They contain a trait or interface with an implementation, a cross-file import, and in Rust a `macro_rules!` macro. They are under `testdata/` and not in `crates/atlas-resolve/tests/fixtures/scip/` because a `crates/atlas-resolve` folder without a `Cargo.toml` breaks the workspace glob `crates/*` (CI failed on it) until #296 creates the crate; whoever needs them there moves them (`git mv`).

## Not verified

- One run per index; no repeat runs, so times are single samples. Peak memory is from one run each.
- The numbers come from the throwaway program only. `scip stats` was not used (its first call failed on a missing `--from`) and the counts were not cross-checked against it.
- The 4 GB-plus heap for scip-python: not tried without `--max-old-space-size`.
- Behaviour on macOS or Windows.
- Time to produce an index from a cold container (the tools' install time is not in the table, except `yarn install` at 55 s).
- Column units on non-ASCII text.

## Recommendation (the choice is Jon's: open question Q7)

1. Where gate index files come from. Options:
   - **By hand, kept outside the repository** (assumed until Jon rules). Cost: one person, about 4 minutes of indexer time in total plus 1 minute of dependency install; every pin change means redoing it. About 140 MB in total (sizes above). The harness takes paths. Risk: indexes drift from the pins and nobody notices.
   - **Manual CI workflow, output kept as an artifact or release asset.** Same commands, in a container that already holds a clean checkout and may run Rust build scripts safely. Total runtime about 5 minutes on 4 cores. Needs a workflow file (not made here: `.github/workflows/` is out of scope) and a place to keep 140 MB. This is the one recommended: it makes the exact versions part of the record, the Rust build scripts run in a disposable runner, and the gate does not depend on one machine.
   - **In CI on every run.** Downloads dependencies and runs third-party build scripts on each push for no gain, since the pins do not move. Not recommended.
2. The four pins work as they are; no pin needs to change. excalidraw needs the root run, not `--yarn-workspaces`.
3. Gate harness risks:
   - No Import role in any index: compare imports as references, and take "is this an import" from Atlas's own tree-sitter data.
   - Type-only imports in TypeScript are references like any other.
   - Position encodings differ per tool (UTF-16, UTF-8, unspecified); convert per document before comparing columns.
   - Rust: files excluded by `cfg` or the default feature set have no ground truth (tokio: 108 files); macro-expanded code has symbols with no source of their own; trait implementation relationships are absent.
   - Python: dynamic code (Django models and managers) is only as resolved as static analysis allows, which was not measured here; no symbol kinds, builtins appear as local symbols, the encoding is unspecified; 4.8 GB of memory is needed to index django.
   - Local symbols are per document and must be skipped as edge targets.
   - Each indexer sees its own scope: the harness should only compare edges where both ends are in-repository symbols (package name check above).
