# M2 back end: open questions

Draft numbers map to issues: 01 = #296, 02 = #297, 03 = #298, 04 = #299, 05 = #300, 06 = #301, 07 = #302, 08 = #303, 09 = #304, 10 = #305, 11 = #306, 12 = #307, 13 = #308, 14 = #309, 15 = #310, 16 = #311, 17 = #312, 18 = #313, 19 = #314, 20 = #315, 21 = #316, 22 = #317.

Every gap or conflict found in the SDD while drafting stories 01 to 22, and every choice that is the owner's. Each has a default so no story waits. Numbers (Q1, Q2, ...) are the ones the story files cite. "Stories" lists who relies on the default.

Nothing here was measured or tried; the code facts were read from `main` at 002f38b on 2026-12-13.

## Rulings that change measured gate numbers (answer first)

**Q6. How are "imports" and "calls" ground truth derived from SCIP?** SDD 18.3, 23.3. SCIP holds occurrences (a symbol used at a position, with a Definition role or not), not edges, and has no "call" role. The targets (imports 99% precision and recall, calls 90% and 80%) are meaningless until the derivation is fixed.
- (a) Call truth: every non-definition occurrence of a function or method symbol outside import lines, as an edge from the enclosing Atlas symbol to the target. Import truth: file A to file B when an import line of A has an occurrence of a symbol defined in B (plus module symbols on import lines).
- (b) Call truth restricted to occurrences that sit on a call expression as Atlas parsed it (measures resolution only, not detection; flatters recall).
- (c) File-level only for both kinds (any occurrence of a symbol of B in A is an import; calls scored file to file).
- Default: (a). Stories: 13, 14, 22.

**Q7. Which repositories, which SCIP indexers, and does this run in CI?** SDD 18.3 says "measured in CI against SCIP indexes of the test repositories"; 23.1 says "on the test repos". CI fetches no test repository today. Indexers need the project's dependencies installed and may run its build scripts.
- Repositories: (a) the four with a tier 1 language of M2: `excalidraw`, `django`, `tokio`, `ripgrep`; (b) add `bevy`.
- Where indexes come from: (a) made outside CI by the documented procedure of story 12 and passed by path, CI runs the harness on small committed fixtures only; (b) a manual CI workflow makes them and stores artifacts; (c) made in CI on every run.
- Default: four repositories; (a). This narrows "measured in CI" and needs the owner's yes. Confirm also that running third-party indexers on test repositories as a developer tool is acceptable (SDD 20 forbids the product from running project code, not the test tooling). Stories: 12, 13, 22.

**Q8. What population is scored?** SDD 18.3: "for edges marked Resolved or better".
- Default: only edges with both ends inside the repository and mapped on both sides (SCIP symbols with no Atlas node, such as macro-generated items, go to a visible "not comparable" bucket). Precision = true positives / Atlas edges at Resolved or better. Recall = true positives at Resolved or better / truth edges. Likely edges (unique name, mapped-back package exports, inferred Rust modules) do not count toward either target. Alternative: let Likely import edges count for the import target. Stories: 13, 08, 07.

**Q24. Code inside macro invocations.** SDD 21 "Macros and code generation: Parsed as written, not expanded"; QUESTIONS 30 (about 9% of `tokio` items are inside macros). References and `mod` declarations inside `cfg_*!` blocks are invisible, so Rust recall on `tokio` has a ceiling below what SCIP (which expands macros) reports.
- (a) Score as is and report the ceiling; (b) leave truth edges whose site is inside a macro invocation out of the score; (c) parse the bodies of well-known item-wrapping macros (changes SDD 21).
- Default: (a), with the share reported; story 07 infers module paths from file paths (Likely) for files declared only inside macros. Stories: 03, 07, 13.

**Q16. What graph is the blast-radius budget measured on?** SDD 19: "Blast radius, depth 3, 100,000 files: Under 100 ms". The only test repository near 100,000 files is `linux`, which is C; C resolution is M3, so it has no edges in M2.
- (a) A seeded synthetic 100,000-file graph, with the real repositories reported beside it; (b) wait for M3; (c) `chromium` (C++, also M3).
- Default: (a), on the M1 Mac (decision 0001), start nodes the highest in-degree files, p99 over 1,000 queries. Stories: 15, 22.

## The store, size and memory

**Q1. `atlas-index` cannot report links without editing `atlas-app`.** Decision 0037 forbids edits under `crates/atlas-app`. `crates/atlas-app/src/repo/progress.rs` matches `atlas_index::Stage` and `IndexEvent` exhaustively, and `live.rs` and `tests.rs` build `atlas_index::GraphChange` and `IndexSummary` as full struct literals. A new stage, event, or field breaks the app's build.
- (a) New, separate entry points and types (`index_links`, `LinkEvent`, `index_history`, callbacks on `SessionOptions`), off by default in the app; an M2 interface story wires them after M1; (b) allow one mechanical edit to `atlas-app` (add match arms, `..Default::default()`); (c) mark the four types `#[non_exhaustive]` in a small M1-side change now.
- Default: (a). Consequence: until wiring, links exist only through `atlas index --links` and the examples. Stories: 06, 11, 17, 19, 20.

**Q2. Edge grain: symbol-level, file-level, or both?** SDD 18.4 has one `edge` table; 6.1 says calls are symbol to symbol and imports file to file; 4.1 defines reach per file; 18.4 says symbols load per district, so there is no symbol-level structure in memory to walk. Today the in-memory loader drops any edge with a symbol end.
- (a) Store each edge at the finest grain known; derive file-to-file edges at load (a join, more warm-start time, no extra disk); (b) also store a `file_edge` table (faster load, more disk); (c) store file-level only (loses callers and callees for the Connections tab).
- Default: (a), measured by story 02 against the 1 second warm start; fall back to (b). Symbol-level questions go to SQLite. Stories: 01, 02, 17.

**Q3. Index size against the 15% budget.** SDD 19; QUESTIONS 38 (already 27% to 66% of source on small repositories before any M2 table). M2 adds `edge`, `edge_site`, `ref_name`, a larger parse cache (references, bindings, perhaps text), `history`, `blame`, and the text index (decision 0029 counts it in the budget).
- (a) Build, and have every story report bytes per table (`Store::table_bytes`, story 01); rule with QUESTIONS 38 once the numbers exist; (b) set per-table limits now (for example cap sites per edge, drop the string column of the text index); (c) apply the budget to large repositories only.
- Default: (a). Nothing is capped without a ruling. Stories: all that write rows; 22 reports the total.

**Q4. The reverse index from name to referrers: a stored table, or built in memory?** SDD 18.2 names it; 18.4 has no table.
- (a) `ref_name(name hash, file)` in the store (direct lookup after a warm start, more disk); (b) built in memory at session open from the parse cache (no disk, slower open, more memory).
- Default: (a) in the schema; story 06 measures its size on three repositories and sends a sign-off request before story 11 depends on it. Stories: 01, 06, 11.

**Q5. Where raw references live.** SDD 18.2 extracts them; 18.4 has no table.
- Default: only inside the parse cache payload, keyed by content hash (no rows). A cache miss re-parses the file. Stories: 03, 06, 11.

**Q18. `author` and `blame` tables; names and emails in the cache.** SDD 18.4 `history.author` is an integer with no table behind it; Owners and Knowledge risk (SDD 9) need blame lines per author. SDD 20: the cache is user-only.
- Default: add `author(id, name, email)` and `blame(file, author, lines)`; store name and email as git has them after `.mailmap`; keep them out of dumps and golden files. Alternative: store a hash of the email. Stories: 01, 18, 19.

**Q21. Text index layout and phrase search.** SDD 18.4 still shows `fts5(path, body)`; decision 0029 accepted the research layout (contentless, three columns, per symbol) in principle. SDD 10 promises "`text:` and a phrase"; the size-friendly `detail=column` cannot answer phrase queries, and `detail=full` measured 18.7% of source on `linux` by itself (research section 11).
- (a) `detail=column`, phrases confirmed by re-reading the file's lines; (b) `detail=full`; (c) `detail=none`.
- Default: (a). Also assumed: files that are not parsed (config, docs, no grammar) are not in the text index in M2. Stories: 01, 20.

**Q22. Name search: memory, and what "ranked by reach" means.** SDD 10; 4.1 defines reach for files only; 18.4 says symbols load per district, but a name index must hold every symbol name.
- Default: a compact all-symbols name index in memory if it fits the SDD 19 memory rows (story 21 measures it at 10,000,000 symbols); a symbol takes its file's reach; order is match tier (exact, prefix, word start, other), then reach, then score. Alternatives: reach weighted into one score; exported and top-level symbols only. Stories: 21.

## Resolver rules

**Q9. Module declarations, and imports that leave the repository.** SDD 6.1 "Imports: File A depends on file B. Import and include statements". Rust `mod a;` is not an import statement, but without an edge most Rust files have no inbound edge and count as unused. SDD 4.1 docks ("one per direct dependency declared in a manifest") are in the map epic, not here.
- Default: `mod a;` gives an Imports edge from the declaring file to the module file. An import of a package outside the repository creates no node and no edge in M2 back-end work; it is counted. External nodes and docks come with the map stories. Stories: 05, 07, 08, 09, 17.

**Q10. Source and target of each edge kind.** SDD 6.1 gives "File A", "Symbol A", "A" loosely.
- Default: Imports is always file to file. Calls, UsesType and Inherits go from the enclosing symbol (or the file, for top-level code) to the target symbol. Edges inside one file are kept at symbol level and dropped from the file-level projection. Reading a constant or field has no edge kind and records nothing. JSX component use counts as a call. Stories: 04, 05, 14.

**Q30. Candidate cap.** SDD 18.3 step 4: "Several possible targets are all recorded at the lowest confidence." A call to `get` or `new` matches hundreds of definitions; recording all of them multiplies the store and the Possible ribbons.
- (a) Record all, as written; (b) record only when there are at most 8 candidates, else record none and count it; (c) record the 8 nearest (same module, then same unit).
- Default: (b). This narrows the SDD. Stories: 05, 10.

**Q31. Does a constructor-initialised local count as a "declared or annotated type"?** SDD 18.3: "Method calls resolve through the receiver's declared or annotated type when one is in scope." `let x = Foo::new()` and `x = Foo()` write the type at the binding but are not annotations.
- Default: yes, when the variable is bound once in the function. One rule to switch off if the answer is no (lower recall, slightly higher precision). Stories: 10.

**Q28. SCIP import: where the file is, replace or add, and staleness.** SDD 18.3 step 1: "If an index file is present, its definitions and references are taken as exact."
- Default: the path is given on the command line (`--scip`), no automatic search; per file, SCIP edges replace resolver edges of the kinds SCIP expresses; a document that no longer matches the file on disk is skipped and the resolver's edges are kept; after a save, that file's Exact edges are replaced by resolver edges. Alternatives: look for `index.scip` at the repository root or under `.atlas/`; keep stale Exact edges with a marker. Stories: 14.

**Q23. Tests edges.** SDD 6.1 "Tests: A test exercises a subject. Imports from test files, naming"; SDD 9 Tests lens. No story here builds them.
- Default: the resolver writes plain Imports and Calls edges from test files; Tests edges are derived by the lens story. Say if they should be written in the resolve stage instead.

## Graph queries

**Q11. Cycles: which edges, and what is "every cycle"?** SDD 6.5 says "Every import cycle between files and between modules"; 6.1 says cycles are computed over all four dependency kinds; SDD 9 Cycles lens shows "Size of the cycle". Listing every elementary cycle is exponential.
- Default: dependency kinds at Likely or better; one cycle per strongly connected component with more than one member; size is the member count; one shortest loop kept for drawing. Alternative: imports only. Stories: 16.

**Q12. Hubs: direct or transitive dependants?** SDD 6.3: "A file that more than 5% of non-test files depend on, with a floor of 20 files".
- Default: direct dependants (fan-in) at Likely or better. With transitive dependants most core files would be hubs. Stories: 16.

**Q13. Reach is exact and for every file.** SDD 4.1. Exact transitive counts need set unions; on a dense 1,000,000-file graph that may cost too much time or memory.
- Default: exact; story 16 measures at 100,000 and 1,000,000 synthetic files and reports. If it is too slow: approximate counting, or exact only for the top of the order; either changes the SDD. Also assumed: a path may pass through test files, but test files are not counted. Stories: 16, 17.

**Q14. Unused code before entry points exist.** SDD 6.5 exempts "entry points" and things "named by an adapter"; both are M3.
- Default: M2 also exempts functions named `main`, crate roots and package entry files found by the resolvers (`lib.rs`, `main.rs`, `src/bin/*`, `exports` and `main` targets, `__init__.py`, `__main__.py`), tests, and exported symbols; `atlas query unused` marks its output provisional until M3. Alternative: do not ship unused until M3. Stories: 17.

**Q15. Path between: how many paths, which direction?** SDD 6.5: "the shortest dependency paths that link them".
- Default: directed along dependencies, tried from A to B then B to A; all shortest paths up to 20; Likely or better. Stories: 15, 17.

**Q17. Blast radius of a symbol.** SDD 6.5 "Everything that depends on the selection"; the selection can be a symbol, but in memory edges are file to file.
- Default: in M2 back-end work a symbol is answered at its file's grain, and the JSON says so. Symbol-grain blast radius (first hop over symbol edges from SQLite) is left to the tools story. Stories: 15, 17.

**Q27. `atlas query` JSON shapes.** SDD 18.7 says "prints JSON" and nothing more.
- Default: the shapes written in story 17, to be kept in step with the MCP tools of decision 0029 (slice C1). Stories: 17.

## Git history

**Q29. Merges, renames and shallow history.** SDD 6.1, 9, 21 do not say.
- Default: merge commits contribute no line statistics and no co-change pairs (like `git log --no-merges --numstat`); renames are followed so history sticks to the current path; committer time is used; a shallow clone is reported as incomplete with the oldest commit time. Stories: 18, 19.

**Q20. Changes-with details.** SDD 6.1: "at least 5 shared commits and 30% overlap", "skipping commits that touch more than 50 files", "30% of the commits of the less-changed file".
- Default: the less-changed file's commit count includes commits over 50 files; one stored edge per unordered pair (source = the path that sorts first), `count` = shared commits, confidence Exact (the SDD's confidence levels do not describe a measured co-change); "whole history" means whatever history the clone has. Stories: 18, 19.

**Q19. When blame runs.** SDD 9 needs blame for Owners and Knowledge risk; no budget names it. Blame of every file can be slow.
- Default: off by default in the CLI (`--blame` turns it on) until story 18 has measured it; in the app later, in the background after everything else, text files that are not generated or vendored, redone only for files touched by new commits. If gix blame is not good enough, the SDD's fallback `git2` needs its own licence ruling before it is added. Stories: 18, 19.

## Budgets

**Q25. The 150 ms save budget when a save touches many files.** SDD 19 "Update after a file save: Map reflects it within 150 ms"; 18.2 says referrers are re-resolved. Renaming a function used by thousands of files cannot be re-resolved in 150 ms.
- Default: within the budget, the saved file's own edges are right and edges into removed symbols are gone; referrers beyond 200 files are corrected in the background in batches; the report states the time to full correctness. Stories: 11.

**Q26. Which repository proves "Cold index, 10,000 files: under 5 seconds to full symbols and connections"?** SDD 19 names no repository; history, blame and the text index are not mentioned in the row.
- Default: reported on `django` and `excalidraw`, judged on the M1 Mac; "connections" means walk, parse, resolve and measure; history, blame and text index times are reported separately and not counted in the row. Stories: 06, 17, 22.

## Things to know that are not questions

- Decision 0037 is in `docs/decisions/` and is the basis for all of this; AGENTS.md's rule 1 still holds, so every default above that narrows or adds to the SDD needs a decision record before it is relied on at the gate (Q6, Q7, Q8, Q16, Q21, Q30 in particular).
- `nucleo-matcher` (the best-known Rust fuzzy matcher) is MPL-2.0 on the registry and so not usable; story 21 writes its own matcher.
- `scip` 0.10.0 is Apache-2.0 and depends on `protobuf` =3.7.2 (MIT), read from the registry on 2026-12-13; deeper dependencies were not checked.
- gix 0.91.0 lists `blame` and `mailmap` features on the registry; how complete its blame is was not checked.
- The bundled SQLite (3.55.0 in `libsqlite3-sys` 0.41.0, per `Cargo.lock` and the local registry copy) is built with FTS5 and `dbstat`; whether the wasm32 build has them was not checked.
