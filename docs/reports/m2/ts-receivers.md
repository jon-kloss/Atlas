# TypeScript and JavaScript receiver types and import misses (#406)

Machine: cloud container, Intel Xeon 2.30 GHz, 4 cores, 15.7 GB RAM, Linux (host label `cloud-linux`). excalidraw at `a2ec2889babf7d2295469c6d90ebe77fae57df84` (v0.18.1), history depth 2500. SCIP index made as in `docs/research/scip-indexes.md`: `yarn install --frozen-lockfile --ignore-scripts`, then `scip-typescript` 0.6.2 from the root (15.7 s, 17,079,733 bytes). No excalidraw code or install script was run. The index file is not committed.

Before is `main` at `c596ee9`; after is this branch. Both measured with `atlas-bench accuracy --lang typescript --store <index.sqlite>`, the store from `cargo run --release -p atlas-index --example index -- <repo> --links --store <file>`.

**The committed harness refuses this index.** Bug #402's fix compares the SCIP document language with `typescript` and `typescriptreact`, but scip-typescript 0.6.2 writes `TypeScript` and `TypeScriptReact`, so the check still fails (6,051 of 12,400). This branch compares the language case-insensitively (`crates/atlas-resolve/src/scip/truth.rs`), with a test. Both rows below were measured with that one-line change; the before row equals the M2 report's figures.

## Accuracy against SCIP, edges at Resolved or better

| | imports precision | imports recall | calls precision | calls recall |
| --- | --- | --- | --- | --- |
| before (main) | 99.87% | 89.90% (341 misses) | 99.95% | 82.53% |
| after | 99.88% | 99.94% (2 misses) | 99.95% | 88.81% |

Truth edges: imports 3,375; calls 6,680 before and 6,677 after (174 not comparable): three `export { X }` lines are import lines now, and the harness counts references on import lines as imports, not calls. Imports false positives stay at 4. Other thresholds after (before): calls at Likely or better precision 95.03% (94.33%), recall 91.84% (89.93%); at any confidence 79.78% (76.42%) and 93.22% (93.11%). No call that the truth has and Atlas found before is missing after (the miss lists compared line by line). Imports edges added: 334 (333 Resolved, 1 Likely), and 6 raised from Likely to Resolved.

## Import misses on main, by cause (step 1)

| Cause | Misses | Whose |
| --- | --- | --- |
| The truth edge goes to the file that defines a name behind a barrel's re-exports; Atlas linked only the file the specifier names | 326 | The truth counts every defining file of the names on an import line (and the specifier's file). Atlas already linked the defining file for Rust. Fixed. |
| of which named `export {..} from` only | 148 | |
| of which `export *` only | 143 (128 through `@excalidraw/*` packages) | |
| of which `import type` | 35 | |
| `export { MainMenu }` without `from` of a name the barrel imported | 7 | Atlas: not handled. Fixed (the parse records it as a re-export). |
| Relative folder import (`..`, `.`) of a package folder whose `main` and `types` are unbuilt outputs: mapped back at Likely | 6 | Atlas: TypeScript falls back to the folder's `index` when the entry file is missing. Fixed (Resolved). |
| A bare specifier declared by `declare module "x"` in a repository `.d.ts` | 2 | Not handled (ambient modules). Not fixed. |
| Path aliases, index files, dynamic `import()` | 0 | |

Classification script: a statement's specifier resolved by hand, then re-export chains followed through `export ... from` lines; every miss fell in one group.

False positives after: the same 4 as before, side-effect imports of a `.d.ts` (`import "@excalidraw/excalidraw/global"`), which have no symbol occurrence in the truth. A default export re-exported through a barrel gives a defining-file edge only when that file exports a symbol of the imported name or exactly one symbol: `export default React.memo(InteractiveCanvas, ..)` exports no symbol and gets none (the truth has none either).

## Edge diff, cold index before and after (excalidraw)

| Kind | Change | Edges |
| --- | --- | --- |
| Calls | Likely to Resolved | 288 |
| Calls | Possible to Resolved | 123 |
| Calls | added Resolved | 6 |
| Calls | added Likely / Possible | 2 / 2 |
| Calls | Likely to Possible | 1 |
| Calls | removed Likely | 48 |
| Calls | removed Possible | 302 |
| Imports | added Resolved | 333 |
| Imports | added Likely | 1 |
| Imports | Likely to Resolved | 6 |

Totals: Calls Resolved 5,890 to 6,307, Likely 878 to 543, Possible 1,773 to 1,351; Imports Resolved 3,060 to 3,399, Likely 20 to 15. UsesType and Inherits unchanged. The golden snapshot (`testdata/golden/excalidraw.*`, re-blessed and checked with `--check-golden`): edges 15,934 to 15,928, sites 27,065 to 26,778.

The removed calls are, from a sample of 12 removed Likely edges read by hand, calls of local function values that the unique-name step had linked by name (`const { t } = useI18n(); t(..)` to `i18n.ts::t`, a destructured `focusContainer()` to `App.focusContainer`), now outside; and Possible candidates beside a call that is now Resolved. None of the removed edges was a truth edge (no new call misses against SCIP).

Hand check: 30 added Resolved call edges, chosen at random (seed 406) from the 417 new or upgraded ones, read against the source: 30 correct. They were through class fields (`this.scene` typed `Scene`, `this.actionManager`, `this.portal`, `this.store`), top-level `const mouse = new Pointer(..)` in tests, a typed parameter (`scene: Scene`), a constructed local (`new Emitter(..)`) and a chain through a return annotation (`Scene.getScene(..)?.triggerUpdate()`, `Scene | null`).

## What is left (calls at Likely or Possible that the truth has)

The largest group is `app.scene.x()` (about 70 sites): `app` is typed `AppClassProperties`, a type alias of an object type whose `scene` is `App["scene"]`. Type aliases and indexed access types are not written types in this story. Next: JSX of default-imported components (`<Trans>`, Likely by design for default imports), and destructured parameters (`({ actionManager }: Props)`).

## Time and size (excalidraw, 4 threads)

| | main | this branch |
| --- | --- | --- |
| parse stage (cold index, walk to store), median of 5 | 805 ms (750 to 892) | 879 ms (812 to 966): about +9%, the ranges overlap |
| links stage total, median of 5 | 0.34 s (0.34 to 0.45) | 0.41 s (0.36 to 0.44) |
| resolve stage peak memory, one run each | 58.3 MiB | 63.8 to 69.6 MiB over three runs |
| parse cache, in memory | 527,638 bytes | 674,612 bytes (+28%, the TypeScript bindings) |
| parse cache on disk | 962,560 bytes | 1,228,800 bytes |
| index without the parse cache | 2,981,888 bytes | 2,977,792 bytes |

Incremental: `ATLAS_EDIT_REPOS=excalidraw cargo test --release -p atlas-index --test links_update seeded_edits -- --ignored --nocapture`: "excalidraw: 200 seeded edits in 115 batches end equal to the cold index".
