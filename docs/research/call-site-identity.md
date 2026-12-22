# Which call did I click? (#644)

**Recommendation for #645, pending approval.** Keep the callee name's UTF-8
byte column and the confidence of each candidate when resolving a call.
Persist them with the site. Keep the existing relationship count for map
consumers. This requires approval for an SDD §18.4 and index format change.
This investigation changes neither. It describes schema 5 at `e7e5abc7`.

## Two different programs give the same call rows

The [integration test](../../crates/atlas-index/tests/call_sites.rs) is part
of CI's `cargo test --locked --workspace` on Linux, macOS and Windows. Its
[TypeScript input](../../crates/atlas-index/tests/fixtures/call_sites/main.ts)
is only read as data. Each row below is one source address in that file.
Lines start at one and columns at zero.

| Caller | Line | Byte | Name as written | Resolved destination |
| --- | ---: | ---: | --- | --- |
| run | 4 | 9 | zoom | left.ts#zulu |
| run | 4 | 17 | zoom | left.ts#zulu |
| run | 4 | 25 | alpha | left.ts#alpha |
| run | 5 | 4 | hit | left.ts#Left.hit |
| run | 5 | 10 | hit | right.ts#Right.hit |
| run | 6 | 2 | zoom | left.ts#zulu |
| main.ts (file) | 8 | 0 | zoom | left.ts#zulu |

The two `zoom` names on line 4 occupy byte ranges `[9,13)` and `[17,21)`.
The preceding `é` takes two bytes. The zero-based character offsets here
are 8 and 16. In general an editor may count UTF-16 units, and display
cells depend on tabs, combining marks and glyph widths. Convert the
verified source prefix to the editor's convention at the boundary.
On line 5 the outer call starts first in the text. Nothing here establishes
execution order (SDD §§7.3–7.4).

| Input | Calls in run, in source order | run → zulu count | `sites_of` lines for that edge |
| --- | --- | ---: | --- |
| Cold | zoom, zoom, alpha, Left.hit, Right.hit, zoom | 2 | 4, 6 |
| Save `  /*é*/ alpha(); zoom();` on line 4 | alpha at byte 9, zoom at 18, Left.hit, Right.hit, zoom | 2 | 4, 6 |
| Also clear line 6 | alpha, zoom, Left.hit, Right.hit | 1 | 4 |

The first save changes the file hash, removes an invocation and reverses
the order of the two remaining names. **All Calls edges and line sites
still agree with cold.** Even perfect sorting of those rows cannot tell
the two inputs apart. A separate top-level edge survives both saves.

The probe checks the parser's ordered coordinates against the text and
round-trips the reference cache codec. It passes one call at a time to
`resolve_file_with` using the same imports, bindings and prepared repository
to check each destination before coalescing. It then checks the full-file
resolver's counts and sites and independently reads the live index after
open and each `apply_batch`. The one-at-a-time pass is a small test oracle.
Production can record the coordinate in the existing resolution loop.

## Where the address goes

1. The [TypeScript query](../../crates/atlas-parse/queries/typescript/refs.scm)
   captures the name, including the property in a member call.
   [Extraction](../../crates/atlas-parse/src/refs.rs) uses tree-sitter
   0.27.2's name start point, adds one to the row and keeps the byte
   column in [Reference](../../crates/atlas-core/src/refs.rs). It orders by
   start byte and kind. The [cache codec](../../crates/atlas-parse/src/cache.rs)
   preserves the column.
2. [resolve_file_as](../../crates/atlas-resolve/src/core/mod.rs) has the
   reference and enclosing symbol (or file). After target selection it
   passes only the line with each candidate to
   [Collector](../../crates/atlas-resolve/src/core/edges.rs), including
   Possible dispatch targets. Within a file, the collector keeps the
   highest confidence per (source, destination, kind, line). `SiteOut`
   drops even that confidence. `EdgeOut` counts distinct lines and carries
   the best confidence across them. Equal-line sites sort by IDs and kind.
3. [rows_of and stored_rows](../../crates/atlas-index/src/links.rs) map
   between these rows and the store. Cold and [incremental](../../crates/atlas-index/src/links_update.rs)
   paths can skip replacement when edges and sites compare equal.
   [replace_file_edges](../../crates/atlas-graph/src/edges.rs) removes
   the owning file's previous rows and inserts sites with `INSERT OR IGNORE`.
   The [WITHOUT ROWID key](../../crates/atlas-graph/src/schema.rs) is
   (file, line, src, dst, kind). A parser or resolver change alone would
   still lose same-line duplicates.
4. `Store::sites_of` reads a single edge in file and line order.
   [The app query](../../crates/atlas-app/src/repo/queries.rs) can gather
   symbol edges for file endpoints, then deduplicates (file, line) and
   sorts by path and line. [LinkRow](../../crates/atlas-api/src/links.rs)
   carries a line. [getEdgeSites](../../ui/src/api/links.ts) returns that
   frame. A new ordered read must bypass this grouping. The integration
   test stops at the store, the app and wire path were inspected in source.

## Proposed read and write contract

- Extend `edge_site` with a position key and per-candidate confidence.
  One possible primary key is (file, src, kind, line, position, dst).
  Use a non-null integer position because the key is WITHOUT ROWID.
  Encode known byte columns directly, including zero, and reserve -1
  for unknown. Expose an optional coordinate and explicit location
  precision. Leave missing lines absent at the boundary. An unknown
  column gives at most line evidence. Unknown multiplicity stays unknown.
- For a given indexed file revision group candidates at the same known
  (caller, kind, line, byte column) as one occurrence. Retain stable
  NodeIds for both ends, with the owning file and each candidate's own
  confidence (SDD §§6.1–6.2, 18.3). Filter Possible per candidate.
  A location can be precise while dispatch remains uncertain. Never
  assign file-only evidence to a nearby symbol or invent a sequence
  within an unresolved line. Preserve the current self-edge policy.
  [SCIP import](../../crates/atlas-resolve/src/scip/import.rs) also
  emits lines today. Keep its Exact target confidence separate from
  location precision until the source encoding and range can be verified.
- Resolve the caller's owning file, then range-read its Calls in one
  bounded query using the key prefix. Join node IDs to stable hashes.
  Order known positions by line and byte with deterministic candidate
  ties. Cap and signal truncation, including incomplete candidate groups.
  Reverse lookup can use the incoming edge to obtain the caller and
  the same site range. Keep legacy distinct-line counts, best confidence
  and grouped inspector results. Check dump and golden output separately.
- Replace the file's occurrences and aggregates in one transaction.
  Include position and confidence in equality checks on both write paths
  so the first save above causes a write. Purge removed files and refresh
  affected callers on re-resolution even if their bytes stayed fixed.
  Invalidate derived results on link generation or file hash change.
  Bump the schema version and rebuild older indexes per §18.4. The parse
  payload already contains the column. If extraction semantics change,
  invalidate its fingerprint too.
- Before jumping, check that the current bytes match the indexed hash
  and the position is in bounds on a character boundary. On stale,
  missing or unreadable source withhold precise navigation and offer
  refresh. A coordinate belongs only to its indexed revision.

## Alternative and cost

Bounded recovery could load just the caller's cached references keyed
by hash, language and query fingerprint, or reparse a size-limited regular
file after matching its bytes to the index. Apply time and reference
limits and return incomplete evidence when exceeded. Even on a cache
hit, names and lines do not map aliases or repeated methods to targets.
Recovery needs matching resolver state, bindings and any SCIP overlay.
That couples a portable graph read to index services and makes latency
and availability depend on source and cache state. An ordinal alone
can sort calls but still needs recovery to open one.

Persistence costs extra key bytes and rows, but makes the graph answer
independent of disk source reads until navigation. Budget those bytes
as index data under [decision 0041](../decisions/0041-index-size-budget-how-it-is-judged.md)
(100 MB ceiling below 100 MB source, under 15% otherwise). Only the
parse cache is excluded. Leave size, warm read and save latency measurements
against §19 to #641. For #645 reuse these edits on cold and warm opens,
check reverse lookup, unknown positions and mixed confidence, and require
the ordered read to change on **both** saves.
