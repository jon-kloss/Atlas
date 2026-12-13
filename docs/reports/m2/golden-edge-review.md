# Golden snapshots with edges: edges read by hand (story #317)

The four repository snapshots in `testdata/golden/` were rewritten with links and measures (see `testdata/golden/README.md`). The golden `sample.txt` holds no edge rows, so the edges were read from the full dump: `atlas index <repo> --links --dump <file>`, then `python3 -I docs/reports/m2/tools/golden_review.py <dump> <repo> 10 22` (seeded random pick of import and call sites, each shown with its source line, its Atlas confidence and its target). For each site I read the line and the target definition in the source and judged whether the line calls or imports that target. Judgements are mine; the sample is small (130 sites in all).

Repositories at the pins of `testdata/repos.toml`, depth 2500, `extract_format` 8, schema 5. Digests: `atlas index <repo> --links --check-golden <name>` matched twice for each of the four.

## Result

| Group (sampled) | ripgrep | tokio | django | excalidraw | Correct |
| --- | --- | --- | --- | --- | --- |
| Imports (all Resolved or Likely) | 12 | 10 | 10 | 10 | 42 of 42 targets; 1 site line wrong (finding 3) |
| Calls, Resolved | 7 | 3 | 4 | 16 | 30 of 30 |
| Calls, Likely | 4 | 1 | 4 | 2 | 10 of 11 |
| Calls, Possible | 11 | 18 | 14 | 4 | 13 right, 31 wrong, 3 not decidable from the line |

Calls total 88. At Resolved the sample shows no wrong edge, which is consistent with the accuracy precision at Resolved or better in `back-end.md` (0.99 on all three measured languages). `Possible` edges are candidates by name by design (SDD 18.3 step 4); 31 of 44 sampled were not what the line calls, which is why `Possible` edges are not counted in the targets.

## Wrong edges found (findings, not fixed here)

1. **`Possible` call edges ignore the receiver.** `ov.matched(...)` (an `Override`) linked to `IncrementalIgnore::matched`; `SHERLOCK.as_bytes()` (a `&str`) to `LineTerminator::as_bytes`; `src.len()` to `JoinQueue::len`; django `City.districts.count()` to `Paginator.count`; `X.objects.filter(...)` to `CustomQuerySet.filter`, `Library.filter` or `RequireDebugTrue.filter`; excalidraw `elementsMap.get(id)` to `EditorLocalStorage.get`. Rust: ripgrep `crates/ignore/src/overrides.rs:240`, tokio `tokio-util/src/codec/length_delimited.rs:508`. Python: `tests/many_to_one/tests.py:874`. TypeScript: `packages/excalidraw/components/Stats/utils.ts:69`.
2. **Type-qualified calls to a type that has the method resolve to another type.** tokio `tests/tcp_stream.rs:187` `TcpStream::connect(..)` linked to `UnixStream::connect`; `tests/tcp_connect.rs:114` `TcpListener::bind(..)` to `TcpSocket::bind`; `tests/uds_datagram.rs:296` `UnixDatagram::bind(..)` to `UnixListener::bind`. All `Possible`. Probably a test file reaching the type through the external crate path `tokio::net::...`.
3. **A `mod` inside a macro invocation gets site line 1.** tokio `tokio/src/io/util/mod.rs`: `mod read_buf;` is inside `cfg_io_util! { ... }` (line 49 of the file); the import site says line 1, confidence `Likely`. The target file is right.
4. **A `Likely` method edge through an iterator adapter.** ripgrep `crates/globset/src/lib.rs:485` `it.peek()` (a `Peekable`) linked to `Parser::peek`.
5. **Calls on the wrong `Possible` candidate when an exact one exists in scope.** tokio `benches/sync_mpsc.rs:253` `b.iter(..)` (criterion) linked to a bench function named `iter` in another file.

Not decidable from the line (3): ripgrep `crates/ignore/src/dir.rs:1605` and `:1353` (which `matched` and `is_whitelist`), tokio `tokio/src/runtime/time/entry.rs:390` (`load` of an atomic that exists in two cfg variants).

## What was not done

- 130 sites of about 297,000 sites in the four graphs (20,891 + 48,616 + 200,354 + 27,065); no confidence interval is claimed.
- The sample is of sites; edges at file grain were not read separately.
- The `UsesType` and `Inherits` edges were not sampled; accuracy against SCIP covers imports and calls only.
