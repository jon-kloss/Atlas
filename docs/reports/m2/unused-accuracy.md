# Unused list accuracy (#548)

Measured 2026-12-15 in a Linux cloud container (4 cores). The "before" tables are from main `71ffabe`. The "after" counts are from this branch, which is based on main `1e229b7`. Between those two commits only #499 (parse time limits) landed, and the four golden snapshots, which hold the unused marks, are identical on both. Repositories are at the pins of `testdata/repos.toml`, indexed with `atlas index <repo> --links` then `atlas query unused <repo> --symbols --include-possible`. Source was read as text only; no analysed code was run.

## What is listed (before this fix)

| Repository | Unused | Possibly unused |
| --- | ---: | ---: |
| ripgrep | 2 | 82 |
| tokio | 6 | 401 |
| django | 335 | 6 |
| excalidraw | 449 | 16 |

## Causes, every listed symbol

A script classified each listed symbol by the occurrences of its short name outside comments and strings (first match wins; a heuristic, checked by the hand sample below).

| Cause | ripgrep | tokio | django | excalidraw |
| --- | ---: | ---: | ---: | ---: |
| Method called by name, receiver not typed or dispatched through a trait or enum | 69 (82%) | 312 (77%) | 3 (1%) | 23 (5%) |
| Plain call by name, no edge | 2 (2%) | 36 (9%) | 5 (1%) | 21 (5%) |
| Trait implementation member missed by the exemption (module prefix) | 6 (7%) | 29 (7%) | | |
| Trait implementation method | | 3 (1%) | | |
| Function, class or method read as a value only (passed, registered, wrapped, in a dict, JSX element) | 7 (8%) | 24 (6%) | 105 (31%) | 53 (11%) |
| Module-level constant read as a value | | | 39 (11%) | 233 (50%) |
| Nested function returned by its enclosing function | | | 103 (30%) | |
| Nested function used by its enclosing function | | | 50 (15%) | 3 (1%) |
| Method of a subclass (override, called by the base) | | | 6 (2%) | |
| Dunder method missed by the exemption (qualified name) | | | 6 (2%) | |
| React lifecycle method or constructor | | | 2 (1%) | 32 (7%) |
| TypeScript ambient declaration (`.d.ts`) | | | | 16 (3%) |
| Generated file not flagged (`woff2-bindings.ts`, Emscripten output) | | | | 74 (16%) |
| Used only by tests | | | 2 (1%) | |
| No other mention of the name | | 3 (1%) | 20 (6%) | 10 (2%) |
| **Total** | **84** | **407** | **341** | **465** |

Generated-file symbols are counted once, under the generated row.

## Hand sample

40 symbols per repository, seeded random, each read at its definition and its uses.

| Repository | Used | Truly dead | Main causes of the used ones |
| --- | ---: | ---: | --- |
| ripgrep | 36 | 4 (3 listed as possibly unused) | method on a value 24, passed as a value 4, plain call 3, cfg-gated caller 3 |
| tokio | 37 | 3 (1 listed as possibly unused) | method on a value 19, cfg-gated caller (loom, windows, io-uring) 11, plain call 6 |
| django | 40 | 0 | nested function 19, class used as a value 7, passed as a value 6, constant 5 |
| excalidraw | 38 | 2 (one a deliberate `type _ = Assert<..>`) | constant 18, passed as a value 11 |

## The django move from 310 / 27 to 335 / 6

It is #461 (pull request #468, merge `8be28e6`): `8be28e6^1` lists 310 unused and 27 possibly unused, `8be28e6` lists 335 and 6, measured on the same pinned django. 21 nested functions went from possibly unused to unused and 4 nested functions were newly listed, such as `get_geometry_converter.converter` and `Library.filter.dec`. The edges #461 removed were unique-name matches from unrelated callers of the same short name, so the edge change is right. The nested functions are used by their enclosing functions, which the proposed nested-function rule would cover.

## Fixed in this story (no change to the definition)

- The Rust resolver missed `flags::parse()` in ripgrep. `flags` declares `mod parse;` and re-exports `parse::parse`. The module lookup's cycle guard dropped the re-export, so the call fell to Possible unique-name matches. A re-entered lookup now still answers with the module's own items and child modules. On tokio the same pattern (`mod sleep; pub use sleep::sleep;`) moves 193 Likely and 79 Possible call edges to Resolved, replaces 86 Possible edges with the one right target and adds 42 Resolved call edges and 58 Tests edges.
- The dunder exemption now also matches a qualified name (`Cls.__reduce__`), and the trait-implementation exemption now matches names with a module prefix (`sinks::<Lossy as Sink>::Error`).
- The `--include-possible` help now says the symbol list needs `--symbols`.

After the fixes: ripgrep lists 2 unused and 75 possibly unused, tokio 6 and 370, django 329 and 6, excalidraw 449 and 16.

Proposed rules that change SDD 6.5 are held for Jon (open question 45) in pull request #555. Its description gives the counts after each rule; these counts are without them.
