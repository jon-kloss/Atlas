# Index size against the 15% budget (spike #376)

Every measured number here comes from one machine. It is the Linux cloud container the research session ran in: Intel Xeon at 2.10 GHz, 4 vCPU and 15 GiB of memory. Atlas was at `main` commit `ec82b7b` (schema version 4). The stores were written by the bundled SQLite 3.55.0 (rusqlite 0.44, libsqlite3-sys 0.41) and analysed with SQLite 3.53.1 through Python. Anything that is not a measurement is marked **estimate**. Nothing here was run on the Mac or the Windows desktop. No analysed repository's code was run. The document contains no author names or emails.

## 1. Answer in short

- **The 15% budget is missed by a factor of 7 to 12 on the small, code-dense repositories.** With links and the text index on, the store is 109 to 182% of source on ripgrep, tokio and django. Excalidraw (12.8%) and linux (7.2%) pass only because of what their "source" holds. 89% of excalidraw's bytes are not code (images, fonts, JSON, Markdown). Linux has no C symbols yet: M1 has no C symbol query, so its 66,000 C files give 17,507 symbols against M0's 950,315. Measured against bytes in parsed languages, every repository except linux is at 115 to 254%.
- **Every measured saving combined (package G) reaches 46 to 71% of source on the dense three.** That package uses dense node numbers, two trimmed indexes, path stored once per file, VACUUM, and the parse cache moved out of the index. Package D keeps the cache in the index, compressed, and reaches 58 to 100%. Getting to 15% on those repositories would need about 4 times more than all of this. Only dropping features goes further: links, sites or the text index.
- **Recommendation.** Adopt package D as one story. It shrinks the index by about 45% on the dense three (42 to 68 points of source) with no lost feature. Single-key lookups got slower by at most about 4 µs; loading every edge or node can take a few milliseconds longer (section 5). Then Jon decides two things the SDD leaves open:
  - whether the parse cache counts. It is 23 to 48% of the store on the small repositories.
  - what "source" means and on which repository the 15% is judged. Section 8 gives the options.

## 2. What the 15% is and what M0 measured

- **SDD 19** says "Index on disk: under 15% of the source size". It defines neither "index" nor "source". Decision 0029 adds that the 15% includes the full-text index. Question 38 (`docs/plan/QUESTIONS.md`) keeps the budget, expects a shrink story before the M1 gate, and leaves to that story whether the parse cache counts.
- **M0 never measured index size.** The M0 index benchmark (`docs/reports/m0/m1-mac-index-cold.json`, pinned linux, M1 Mac) records time only. Its `budget_share` row (0.62) is `index_total_s / 45 s`, a share of the time budget, not of disk. `docs/reports/m0/GATE.md` has no "index on disk" row. No gate report holds an M0 or M1 index-size number.
- **What the tools count today.** "Source" in `IndexSummary::source_bytes` (`crates/atlas-index/src/cold.rs`) is the sum of the sizes of every file the walk keeps after ignore rules. That includes files with no grammar: documentation, images, data, lock files. "Index" in the `index` example and in `atlas index --json` is the size of the one SQLite file, `index.sqlite`. That file holds the parse cache too. The cache is a different thing from the graph, but it lives in the same file (story #80).

## 3. Method

- **Repositories.** Fetched with `cargo run --release -p atlas-testrepos -- fetch ripgrep tokio django excalidraw linux --dir <scratch>`. Pins are as in `testdata/repos.toml`: ripgrep 16.0.0, tokio 1.54.1, django 6.1.4, excalidraw v0.18.1, linux v7.3, with the default history depths.
- **Cold index.** `cargo run --release -p atlas-index --example index -- <repo> --links --store <file>`, with the text index on (the default). The example reads the commit order but stores no history rows. History was measured separately with `atlas index <repo> --links --history --json --cache-dir <dir>` (section 4.3).
- **Breakdown.** `python3 -I docs/research/index-size/breakdown.py <store> <source bytes>` gives bytes per table and per index from `dbstat`. The bytes are whole pages, so they include free space inside pages and overflow pages.
- **Savings.** `python docs/research/index-size/savings.py <store> <source bytes> <scratch>` runs each change on its own copy of the store, made with `VACUUM INTO`, and then runs VACUUM again. The comparison is therefore always between fully packed files. The script needs the `zstandard` and `lz4` Python packages for the cache rows. Full-text variants are rebuilt from the index's own terms through `fts5vocab(instance)`. A detail=column index keeps which words are in which column of each row, so it can be rebuilt exactly, word counts aside. A same-options rebuild came out within 0.3% of the original.
- **Query cost.** `python3 -I docs/research/index-size/queries.py <store> <scratch>` runs 300 random keys per lookup through Python's sqlite3, with a warm page cache. Each figure includes 2 to 5 µs of Python call overhead.

These are scratch-copy prototypes in SQL. No crate or schema was changed.

## 4. Per repository

### 4.1 Headline

Shares are of "source" as defined in section 2. "Code bytes" are the bytes of files in a language Atlas parses (it has a grammar and the file was parsed).

| Repository | Source bytes | Code bytes | Files | Symbols | Edges | Sites | Index as written | % of source | % of code bytes | Nodes and metrics | Links | Text | Parse cache |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ripgrep | 3,359,167 | 1,988,094 | 231 | 3,557 | 12,641 | 16,841 | 3,985,408 | **118.6** | 200.5 | 25.5 | 49.5 | 17.3 | 24.5 |
| tokio | 6,385,819 | 5,966,648 | 886 | 9,583 | 31,772 | 39,002 | 11,628,544 | **182.1** | 194.9 | 37.7 | 71.1 | 24.1 | 48.3 |
| django | 45,728,532 | 19,578,598 | 7,016 | 45,426 | 147,725 | 200,354 | 49,795,072 | **108.9** | 254.3 | 30.1 | 41.7 | 13.4 | 23.5 |
| excalidraw | 52,757,233 | 5,899,558 | 1,116 | 3,656 | 15,934 | 27,065 | 6,762,496 | **12.8** | 114.6 | 2.4 | 5.1 | 1.9 | 3.2 |
| linux | 1,700,267,028 | 1,472,889,512 | 104,254 | 17,507 | 22,114 | 30,827 | 122,359,808 | **7.2** | 8.3 | 2.5 | 0.2 | 3.7 | 0.7 |

The last four columns are percentages of source. "Nodes and metrics" is `node`, its three indexes and `metric`. "Links" is `edge`, `edge_dst`, `edge_site`, `ref_name` and `ref_name_file`. "Text" is the `text_index_*` shadow tables plus `text_row` and its index. The remainder, about 0.1 to 1.8%, is empty tables: each of the 30 or so schema objects takes at least one 4 KiB page.

The parse cache is reported separately here, as the issue asks. Its share of the file is 21% (ripgrep), 27% (tokio), 22% (django), 25% (excalidraw) and 10% (linux).

**Linux caveat.** The linux row has no C symbols and almost no links, because C has neither a symbol query nor a resolver yet. Only its Rust and Python files have symbols. **Estimate:** when C symbols arrive at M0's count (about 950,000), the store would grow by about 300 bytes per symbol for node rows, indexes and metrics, which is +17% of source. With links at django's density, about 420 bytes per symbol, it would grow by another +23%. Linux would then be at roughly 45% of source as written today. These per-symbol figures come from the django and tokio breakdowns, not from a linux run.

### 4.2 Breakdown per table and index (bytes on disk, % of source)

| Object | ripgrep | tokio | django | excalidraw | linux |
| --- | ---: | ---: | ---: | ---: | ---: |
| `parse_cache` | 823,296 (24.5) | 3,084,288 (48.3) | 10,760,192 (23.5) | 1,699,840 (3.2) | 11,939,840 (0.70) |
| `edge_site` | 692,224 (20.6) | 1,617,920 (25.3) | 8,155,136 (17.8) | 1,118,208 (2.1) | 1,273,856 (0.07) |
| `node` | 438,272 (13.0) | 1,257,472 (19.7) | 7,360,512 (16.1) | 618,496 (1.2) | 17,276,928 (1.02) |
| `text_index_data` | 389,120 (11.6) | 1,040,384 (16.3) | 3,796,992 (8.3) | 794,624 (1.5) | 58,224,640 (3.42) |
| `edge` | 364,544 (10.9) | 946,176 (14.8) | 4,280,320 (9.4) | 475,136 (0.9) | 659,456 (0.04) |
| `edge_dst` | 327,680 (9.8) | 843,776 (13.2) | 3,866,624 (8.5) | 413,696 (0.8) | 577,536 (0.03) |
| `node_path` | 180,224 (5.4) | 528,384 (8.3) | 2,998,272 (6.6) | 307,200 (0.6) | 7,651,328 (0.45) |
| `ref_name_file` | 143,360 (4.3) | 573,440 (9.0) | 1,413,120 (3.1) | 356,352 (0.7) | 811,008 (0.05) |
| `ref_name` | 135,168 (4.0) | 557,056 (8.7) | 1,339,392 (2.9) | 344,064 (0.7) | 778,240 (0.05) |
| `node_file` | 106,496 (3.2) | 262,144 (4.1) | 1,339,392 (2.9) | 114,688 (0.2) | 2,166,784 (0.13) |
| `node_parent` | 102,400 (3.0) | 270,336 (4.2) | 1,392,640 (3.0) | 126,976 (0.2) | 3,272,704 (0.19) |
| `text_row_node` | 69,632 (2.1) | 180,224 (2.8) | 872,448 (1.9) | 77,824 (0.1) | 1,540,096 (0.09) |
| `text_row` | 65,536 (2.0) | 172,032 (2.7) | 802,816 (1.8) | 73,728 (0.1) | 1,417,216 (0.08) |
| `text_index_docsize` | 49,152 (1.5) | 135,168 (2.1) | 651,264 (1.4) | 57,344 (0.1) | 1,249,280 (0.07) |
| `metric` | 28,672 (0.9) | 90,112 (1.4) | 679,936 (1.5) | 114,688 (0.2) | 11,317,248 (0.67) |

Rows and bytes per row (django, as written):

| Object | Rows | Bytes per row |
| --- | ---: | ---: |
| `node` | 55,707 | 132 |
| `edge_site` | 200,354 | 41 |
| `edge` | 147,725 | 29 |
| `edge_dst` | 147,725 | 26 |
| `ref_name` | 54,452 | 25 |
| `node_path` | 55,707 | 54 |
| `metric` | 35,086 | 19 |
| `parse_cache` | 2,329 | 4,620 |

Other repositories are within about 15% of these per-row figures. The full output for every repository is in the breakdown script's output and can be reproduced with section 3.

**The five largest contributors** on the three repositories over budget are the following.

1. **The parse cache: 24 to 48% of source.** Its payloads are bincode-style bytes holding names and offsets as fixed 4-byte integers, and they compress to 42 to 50% with zstd. Its pages are only 60 to 70% full, because a payload larger than a page spills onto overflow pages and the last one is mostly empty.
2. **`edge_site`: 18 to 25%.** There are three 64-bit node ids per row: src, dst and file. Each takes 8 bytes, because the ids are xxHash3 values spread over the whole 64-bit range (`atlas_core::NodeId`).
3. **`node` plus its three indexes: 25 to 36%.** Every symbol row repeats its file's path, and `node_path` indexes all of those copies. Ids, parents and files are 8 bytes each.
4. **`edge` plus `edge_dst`: 18 to 28%.** These are 64-bit ids again. `edge_dst` costs almost as much as the table it indexes.
5. **The text index: 13 to 24%.** About two thirds of it (62 to 68%; 79% on excalidraw, 93% on linux) is the FTS5 postings (`text_index_data`). The rest is the `text_row` map, its index and `docsize`.

### 4.3 History (not in the table above)

These were measured with `atlas index --links --history` (no blame). They count `history`, `history_file` and `author`.

| Repository | History rows | Bytes | % of source |
| --- | ---: | ---: | ---: |
| ripgrep | 4,230 | 253,952 | 7.6 |
| tokio | 14,994 | 811,008 | 12.7 |
| django | 16,705 | 851,968 | 1.9 |
| excalidraw | 14,404 | 729,088 | 1.4 |

This history is at the test repositories' depth of 2,500 commits. A full history would be larger. Blame was not measured.

## 5. Candidate savings, measured

Each row is one change on a vacuumed copy. It is shown as a saving in percentage points of source against the vacuumed baseline, so the rows can be compared but do not simply add up. The packages in section 6 are measured as a whole.

Baselines, as written and then vacuumed: ripgrep 118.6 → 109.5, tokio 182.1 → 167.5, django 108.9 → 99.8, excalidraw 12.8 → 11.9, linux 7.20 → 6.73.

| Saving | ripgrep | tokio | django | excalidraw | linux | What it costs |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **VACUUM after a cold index** (against as written) | 9.2 | 14.6 | 9.1 | 1.0 | 0.47 | VACUUM time: 16 ms (ripgrep), 70 ms (tokio), 222 ms (django), 33 ms (excalidraw), linux 600 ms. It needs free disk the size of the file while it runs. Writing rows in key order would give most of it for free, but that was not measured. |
| **Dense node numbers** (1..N in every id column; the 64-bit id kept once as `hash` with a unique index) | 24.3 | 33.8 | 19.9 | 2.3 | 0.37 | A schema change touching every id column. Turning a 64-bit id into a number is one index lookup, 5 µs (django). Loading all edges: django (147,725 edges) 89 ms against 95 ms today, 113 ms mapped back to 64-bit ids; linux (22,114 edges) 15 ms against 9 ms, 24 ms mapped back; nodes on linux 77 against 69 ms. Mixed, and in the tens of milliseconds either way. Numbers are local to one store, and anything leaving the store (lock file, API, snapshots) keeps using the 64-bit id. |
| + full-text rowid = node number, `text_row` dropped | 26.3 | 36.8 | 21.9 | 2.5 | 0.32 | As above. The FTS5 rowids stay dense, which story #315 found to be what keeps the postings small. |
| Drop `edge_dst` | 8.9 | 11.7 | 7.5 | 0.7 | 0.03 | `Store::edges_to` scans: 4.4 ms instead of 9 µs (django). It has no caller outside tests today, because inbound queries (fan, blast radius) run on the in-memory graph. |
| Drop `node_path` | 4.9 | 7.6 | 6.0 | 0.5 | 0.41 | `Store::node_by_path` scans: 2.2 ms instead of 9 µs (django). It has no caller outside tests today. |
| `node_path` partial, `WHERE kind != 4` (symbols out) | 4.4 | 6.8 | 4.7 | 0.4 | 0.05 | None measured: 8 µs with the query adding `kind != 4`. |
| Drop `node_parent` | 2.7 | 3.7 | 2.7 | 0.2 | 0.17 | `Store::children` scans: 3.1 ms instead of 10 µs (django). It has no caller outside tests; the scene builds children from the in-memory graph. |
| Symbol `path` NULL (taken from the file node) | 5.6 | 9.4 | 6.7 | 0.6 | 0.07 | A symbol row read with its path takes a self-join: 9 µs instead of 6 µs (django). |
| `ref_name` as one row per file with packed keys (reverse map built in memory) | 5.5 | 12.6 | 4.2 | 0.9 | 0.07 | The name-to-files lookup moves into memory. The build time and heap at open were not measured. |
| `ref_name` keys cut to 32 bits | 1.0 | 2.2 | 0.7 | 0.2 | 0.01 | Each false hit re-resolves one extra file. The collision rate was not measured. |
| `content_hash` cut to 16 bytes | 0.0 | 0.3 | 0.2 | 0.0 | 0.10 | A weaker change check; 128 bits is still far beyond any collision risk here. |
| Parse cache compressed, lz4 | 8.0 | 10.8 | 7.9 | 0.7 | 0.01 | Decoding every payload: 1 to 5 ms. Needs a new dependency. |
| Parse cache compressed, zstd level 3 | 11.6 | 18.5 | 11.5 | 1.3 | 0.11 | Payloads shrink to 0.42–0.50 of their size (0.72 on linux, whose C payloads hold no symbols). Compressing every payload took 6 to 54 ms and decoding 2 to 19 ms (django: 2,329 payloads, 54 and 19 ms) through the C zstd library on one thread. Needs a new dependency: the `zstd` crate is MIT and libzstd is BSD; both still need a `cargo deny` check. |
| Parse cache compressed, zstd level 19 | 12.9 | 20.0 | 12.1 | 1.4 | 0.11 | Compressing is 40 to 45 times slower than level 3 (django: 2.4 s), for about 1 point more. |
| Parse cache outside the index (or not counted) | 24.1 | 46.9 | 23.0 | 3.1 | 0.64 | None to queries. A cold run after the cache file is lost re-parses. The SDD would need to say the cache is not "index". |
| Edge sites: one per edge per file (`edge.count` keeps the total) | 4.3 | 4.0 | 4.0 | 0.7 | 0.02 | The inspector lists one site per file instead of every line. |
| Edge sites: only Calls and Imports | 3.5 | 4.1 | 0.7 | 0.4 | 0.02 | No sites for type uses or inheritance. |
| Edge sites: none (re-derived per file from the parse cache) | 17.8 | 21.5 | 15.4 | 1.8 | 0.06 | Showing sites means re-resolving the file at view time. That was not built or timed. |
| FTS5 `columnsize=0` | 1.5 | 2.1 | 1.4 | 0.1 | not run | **Breaks ranking and deletes.** `search_text` computes BM25 from `text_index_docsize`; SQLite refuses `columnsize=0` with `contentless_delete=1` ("incompatible"), so rows could no longer be deleted (measured without it). |
| FTS5 `detail=none` | 6.2 | 9.8 | 4.9 | 0.7 | not run | **Breaks column filters and ranking.** A `{ident}:` query fails with "column queries are not supported (detail=none)". |
| FTS5 `detail=none, columnsize=0` | 7.9 | 12.1 | 6.5 | 0.8 | not run | As both rows above. |
| FTS5 `optimize` | 0 | 0 | 0 | 0 | 0 | The cold index already leaves one merged segment. |
| FTS5 without `contentless_delete` | 0.1 | 0.3 | 0.2 | 0.0 | not run | Rows could no longer be deleted, which incremental updates need. |
| Page size 1 KiB | 4.4 | 11.1 | 2.5 | 0.6 | −0.17 | Helps small stores, because about 30 schema objects each take at least one page. Costs on linux. Larger pages cost more everywhere: 8 KiB is −7.6 to −0.02, 64 KiB is −64 to −0.07. |
| Text index off | 17.2 | 23.9 | 13.2 | 1.9 | 3.67 | Loses full-text search (decision 0029). Shown for scale only. |

## 6. Packages, measured as a whole (% of source, VACUUM included)

| Package | ripgrep | tokio | django | excalidraw | linux |
| --- | ---: | ---: | ---: | ---: | ---: |
| As written today | 118.6 | 182.1 | 108.9 | 12.8 | 7.20 |
| A: VACUUM, `node_path` partial, `node_parent` dropped | 102.4 | 157.0 | 92.4 | 11.3 | 6.51 |
| B: A + dense node numbers + FTS rowid = node number | 78.2 | 123.0 | 72.4 | 8.9 | not run |
| C: B + symbol path from the file node | 75.2 | 118.3 | 69.0 | 8.7 | not run |
| **D: C + parse cache zstd level 3** | **63.7** | **99.8** | **57.6** | **7.4** | **6.13** |
| E: D + one site per edge per file | 61.6 | 97.9 | 55.5 | 7.0 | not run |
| F: D with 8 KiB pages | 69.0 | 101.9 | 58.0 | 7.4 | not run |
| **G: C with the parse cache outside the index** | **51.1** | **71.5** | **46.0** | **5.6** | **5.60** |

What remains after G (django, % of source): `node` 10.0 (82 bytes per row, now mostly names), `text_index_data` 8.4, `edge_site` 7.9 (18 bytes per row), `edge` 4.7, `edge_dst` 3.9, `node_hash` 2.0, `ref_name` and its index 4.0, `docsize` 1.6, everything else under 1.3 each. On tokio, the text postings alone are 16.5% of source.

## 7. Options ranked by bytes saved per risk

Low risk means no lost feature and no schema meaning changed. Medium risk means a schema change across crates, or a lookup moved into memory. High risk means a feature is lost or a decision would change.

| Rank | Option | Saves (dense three, points of source) | Risk | Cost |
| ---: | --- | ---: | --- | --- |
| 1 | VACUUM after a cold index (or write in key order) | 9 to 15 | Low | 16 to 222 ms on these repositories |
| 2 | Parse cache compressed with zstd level 3 | 11 to 19 | Low | A dependency; 2 to 19 ms to decode everything |
| 3 | `node_path` partial, drop `node_parent` | 7 to 10.5 together (package A against the vacuumed store) | Low | No production caller slows down; tests would scan (3 ms) |
| 4 | Dense node numbers, FTS rowid = node number | 22 to 37 | Medium | A schema change touching every id column, written and read in atlas-graph and atlas-index; 5 µs per id lookup; whole-table loads mixed, up to 6 ms slower on linux edges and 18 ms on django edges mapped back to 64-bit ids |
| 5 | Symbol path from its file | 6 to 9 | Low to medium | 3 µs more per symbol row |
| 6 | Drop `edge_dst` | 7.5 to 12 | Medium | `edges_to` becomes a scan; inbound edges come from the in-memory graph only |
| 7 | `ref_name` per file, packed | 4 to 13 | Medium | A reverse map in memory (build time not measured) |
| 8 | Parse cache outside the index | 23 to 47 | Decision | Only the SDD's definition changes, or a second file in the cache folder |
| 9 | One site per edge per file | 4 | High (feature) | The inspector loses per-line sites |
| 10 | FTS `detail=none` or `columnsize=0` | 1 to 12 | High (feature) | Breaks column filters and BM25 ranking |
| — | Larger pages, FTS optimize, `content_hash` 16 bytes, 32-bit name keys | about 0 or negative | — | Not worth doing |

## 8. Recommendation

1. **One shrink story, package D.**
   - VACUUM at the end of a cold index.
   - Dense node numbers in every id column, with the 64-bit id kept once in `node.hash` and the full-text rowid equal to the node number, so `text_row` goes.
   - `node_path` limited to non-symbols, and `node_parent` dropped.
   - A symbol's path read from its file node.
   - The parse cache compressed with zstd level 3.

   Measured on scratch copies, this takes ripgrep to 63.7%, tokio to 99.8%, django to 57.6%, excalidraw to 7.4% and linux to 6.13% of source. That is about 45% less index on the dense three against the store as written (42 to 68 points of source). It loses no feature; single-key lookups got slower by at most about 4 µs, whole-table loads by up to 18 ms (django, edges mapped back to 64-bit ids).
2. **Jon decides whether the parse cache counts toward the 15%.** If it does not, or it moves to its own file (package G), the numbers become 51.1, 71.5, 46.0, 5.6 and 5.60.
3. **Jon decides what the 15% is judged on.** Even package G misses 15% by a factor of 3 to 5 on small, code-dense repositories. The bytes that remain are names, edges and postings, each a few tens of bytes per symbol or reference, and they scale with code density, not with file count. The options are:
   - (a) Judge the budget on the pinned linux checkout, the repository M0 used for the index time budget. It is 7.2% today, but **estimate** about 45% once C symbols and links exist.
   - (b) Keep 15% for repositories over a size, for example 100 MB of source, and an absolute ceiling below it.
   - (c) Restate the budget per code byte. Measured on that basis today: 115 to 254%; after package D, about 60 to 110% on the dense three (**estimate**: package D's share scaled by source over code bytes).
   - (d) Raise the budget.

   The research cannot pick between these. They are product choices.

## 9. Not verified

- **Not measured on the Mac or Windows.** Every number is from the cloud container. File sizes should not depend on the machine; timings will differ.
- **The packages are SQL prototypes on scratch copies, not Atlas code.**
  - Incremental updates (save, branch switch) were not run against the changed schemas.
  - The real cost of keeping dense numbers stable across incremental updates was not built. Deleted numbers leave holes, and new nodes take the next free number.
- **`ref_name` packed per file:** neither the reverse map's build time nor its heap was measured.
- **Edge sites re-derived from the parse cache:** not built or timed.
- **Rust-side compression cost:** the zstd and lz4 timings went through Python bindings to the C libraries, so they are not measured in Rust. They are a fair guide but not Atlas's numbers.
- **Linux numbers have no C symbols and no C links.** The linux projection in sections 4.1 and 8 is an estimate.
- **History depth:** history was measured at depth 2,500 only, and blame not at all.
- **Timing conditions:** query timings for django ran while another experiment used one of the four cores. The linux timings ran alone: the scans cost 4.6 ms (`node_by_path`), 7.8 ms (`children`) and 0.8 ms (`edges_to`, few edges) against 7 to 21 µs with the index.
- **Linux experiments not run:** the FTS option rows and packages B, C, E and F. Rebuilding linux's text index from its terms takes several minutes in Python per experiment, so the full linux run was stopped after `fts_rebuild_control` and a reduced set was run instead: dense ids with the FTS rowid, text index off, the cache rows, and packages A, D and G (D and G include a rebuild and finished). Cells outside that set say "not run".
