//! SCIP reader, mapping, truth and ratio tests (#308).
//!
//! The main case is a hand-built index over a three-file Rust-like
//! repository whose truth and scores are worked out by hand in the
//! comments. The fixture indexes of #307 are read too.

use std::path::{Path, PathBuf};

use ::scip::types::{Document, Metadata, Occurrence, PositionEncoding, ToolInfo};
use atlas_core::{Confidence, EdgeKind, Lang, NodeId, SymbolKind};
use atlas_resolve::scip::{
    self, AtlasEdge, AtlasFile, AtlasRepo, AtlasSymbol, Encoding, LangGroup, Refusal, ScipIndex,
    Suffix, Target, check_mapping, check_names, check_root, check_stale, compare, derive,
    import_spans, map_index,
};
use protobuf::{EnumOrUnknown, MessageField};

const PKG: &str = "rust-analyzer cargo fx 1.0.0 ";

fn occ(line: i32, col: i32, sym: &str, def: bool) -> Occurrence {
    let mut o = Occurrence::new();
    o.range = vec![line - 1, col, col + 1];
    o.symbol = if sym.starts_with("local ") || sym.contains(' ') {
        sym.to_string()
    } else {
        format!("{PKG}{sym}")
    };
    o.symbol_roles = i32::from(def);
    o
}

fn doc(path: &str, occs: Vec<Occurrence>) -> Document {
    let mut d = Document::new();
    d.relative_path = path.to_string();
    d.language = "rust".to_string();
    d.position_encoding = EnumOrUnknown::new(PositionEncoding::UTF8CodeUnitOffsetFromLineStart);
    d.occurrences = occs;
    d
}

fn meta() -> Metadata {
    let mut t = ToolInfo::new();
    t.name = "hand".into();
    t.version = "1".into();
    let mut m = Metadata::new();
    m.tool_info = MessageField::some(t);
    m.project_root = "file:///fixture".into();
    m
}

fn id(n: i64) -> NodeId {
    NodeId::from_i64(n)
}

fn sym(n: i64, name: &str, kind: SymbolKind, start: u32, end: u32) -> AtlasSymbol {
    AtlasSymbol {
        id: id(n),
        name: name.into(),
        kind: Some(kind),
        start_line: start,
        end_line: end,
    }
}

fn file(n: i64, path: &str, symbols: Vec<AtlasSymbol>, spans: Vec<(u32, u32)>) -> AtlasFile {
    AtlasFile {
        id: id(n),
        path: path.into(),
        lang: Lang::Rust,
        symbols,
        import_spans: Some(spans),
        skip: false,
    }
}

/// src/a.rs (1): `use crate::b::{helper,\n Thing};` on lines 1-2, fn main
/// (10) on 3-8, top-level code on 9.
/// src/b.rs (2): fn helper (20) 1-3, struct Thing (21) 5-7, method run
/// (22) 9-11, const LIMIT (23) 15; `generated` on 13 comes from a macro and
/// has no Atlas node.
/// src/c.rs (3): the crate root, fn unused (30) 1-2.
fn repo() -> AtlasRepo {
    AtlasRepo {
        files: vec![
            file(
                1,
                "src/a.rs",
                vec![sym(10, "main", SymbolKind::Function, 3, 8)],
                vec![(1, 2)],
            ),
            file(
                2,
                "src/b.rs",
                vec![
                    sym(20, "helper", SymbolKind::Function, 1, 3),
                    sym(21, "Thing", SymbolKind::Struct, 5, 7),
                    sym(22, "run", SymbolKind::Method, 9, 11),
                    sym(23, "LIMIT", SymbolKind::Constant, 15, 15),
                ],
                vec![],
            ),
            file(
                3,
                "src/c.rs",
                vec![sym(30, "unused", SymbolKind::Function, 1, 2)],
                vec![],
            ),
        ],
    }
}

fn docs() -> Vec<Document> {
    vec![
        doc(
            "src/a.rs",
            vec![
                occ(1, 0, "a/", true),
                occ(1, 4, "crate/", false),
                occ(1, 11, "b/", false),
                occ(1, 15, "b/helper().", false),
                occ(2, 4, "b/Thing#", false),
                occ(3, 3, "a/main().", true),
                occ(4, 4, "b/helper().", false),
                occ(5, 4, "b/impl#[Thing]run().", false),
                occ(5, 10, "a/main().", false),
                occ(6, 4, "b/Thing#field.", false),
                occ(7, 4, "rust-analyzer cargo std 1.0 vec/Vec#new().", false),
                occ(7, 9, "local 0", false),
                occ(8, 4, "b/generated().", false),
                occ(9, 0, "c/unused().", false),
            ],
        ),
        doc(
            "src/b.rs",
            vec![
                occ(1, 0, "b/", true),
                occ(1, 7, "b/helper().", true),
                occ(2, 4, "c/unused().", false),
                occ(5, 11, "b/Thing#", true),
                occ(6, 4, "b/Thing#field.", true),
                occ(10, 7, "b/impl#[Thing]run().", true),
                occ(13, 4, "b/generated().", true),
            ],
        ),
        doc(
            "src/c.rs",
            vec![
                occ(1, 0, "c/", true),
                occ(1, 0, "crate/", true),
                occ(1, 7, "c/unused().", true),
            ],
        ),
    ]
}

fn index() -> ScipIndex {
    ScipIndex::from_documents(&meta(), docs().iter()).unwrap()
}

fn edge(src: i64, dst: i64, kind: EdgeKind, c: Confidence, line: u32) -> AtlasEdge {
    AtlasEdge {
        src: id(src),
        dst: id(dst),
        kind,
        confidence: c,
        line: Some(line),
    }
}

fn edges() -> Vec<AtlasEdge> {
    use Confidence::*;
    use EdgeKind::*;
    vec![
        edge(1, 2, Imports, Resolved, 1),
        edge(1, 3, Imports, Likely, 1),
        edge(10, 20, Calls, Resolved, 4),
        edge(10, 22, Calls, Likely, 5),
        edge(20, 30, Calls, Exact, 2),
        edge(10, 30, Calls, Resolved, 7),
        // Not comparable: the target is a struct.
        edge(10, 21, Calls, Resolved, 6),
        // Not scored at all.
        edge(10, 21, UsesType, Resolved, 6),
    ]
}

#[test]
fn reads_hand_built_index() {
    let ix = index();
    assert_eq!(ix.meta.tool_name, "hand");
    assert_eq!(ix.docs.len(), 3);
    assert_eq!(ix.docs[0].encoding, Encoding::Utf8);
    // One local occurrence dropped.
    assert_eq!(ix.docs[0].locals, 1);
    assert_eq!(ix.occurrences(), 13 + 7 + 3);
    let run = ix
        .symbols
        .iter()
        .find(|s| s.text.ends_with("run()."))
        .unwrap();
    assert_eq!((run.name.as_str(), run.suffix), ("run", Suffix::Method));
}

#[test]
fn round_trips_through_bytes_and_rejects_garbage() {
    use protobuf::Message;
    let mut ix = ::scip::types::Index::new();
    ix.metadata = MessageField::some(meta());
    ix.documents = docs();
    let bytes = ix.write_to_bytes().unwrap();
    let read = ScipIndex::from_reader(&mut bytes.as_slice()).unwrap();
    assert_eq!(read, index());
    // Cut short in the middle of a document.
    let cut = &bytes[..bytes.len() - 5];
    let err = ScipIndex::from_reader(&mut &cut[..]).unwrap_err();
    assert!(
        err.to_string().contains("not a readable SCIP index"),
        "{err}"
    );
    // A range of two numbers.
    let mut bad = docs();
    bad[0].occurrences[0].range = vec![0, 0];
    let err = ScipIndex::from_documents(&meta(), bad.iter()).unwrap_err();
    assert!(err.to_string().contains("malformed range in src/a.rs"));
}

#[test]
fn refuses_files_over_the_limit() {
    let dir = tempdir();
    let p = dir.join("big.scip");
    std::fs::write(&p, [0u8; 100]).unwrap();
    let err = ScipIndex::read(&p, 99).unwrap_err();
    assert!(
        err.to_string().contains("over the limit of 99 bytes"),
        "{err}"
    );
}

#[test]
fn maps_documents_and_definitions() {
    let ix = index();
    let r = repo();
    let m = map_index(&ix, &r);
    assert_eq!(m.doc_file, vec![Some(0), Some(1), Some(2)]);
    let t = |s: &str| {
        let i = ix
            .symbols
            .iter()
            .position(|x| x.text == format!("{PKG}{s}"))
            .unwrap();
        m.target[i]
    };
    assert_eq!(t("a/"), Target::File(0));
    assert_eq!(t("crate/"), Target::File(2));
    assert_eq!(t("a/main()."), Target::Symbol { file: 0, sym: 0 });
    assert_eq!(
        t("b/impl#[Thing]run()."),
        Target::Symbol { file: 1, sym: 2 }
    );
    assert_eq!(t("b/Thing#"), Target::Symbol { file: 1, sym: 1 });
    assert_eq!(t("b/Thing#field."), Target::Unmapped);
    assert_eq!(t("b/generated()."), Target::Unmapped);
    let std_new = ix
        .symbols
        .iter()
        .position(|x| x.text.contains("Vec#new"))
        .unwrap();
    assert_eq!(m.target[std_new], Target::External);
    let g = &m.groups[&LangGroup::Rust];
    assert_eq!((g.docs, g.docs_matched), (3, 3));
    assert_eq!(g.definitions["namespace"], (4, 4));
    assert_eq!(g.definitions["method"], (5, 4));
    assert_eq!(g.definitions["type"], (1, 1));
    assert_eq!(g.definitions["term"], (1, 0));
    assert_eq!(g.callable_rate(), Some(0.8));
    assert_eq!(g.atlas_symbols, 6);
    assert_eq!(g.atlas_without_definition.len(), 1);
    assert_eq!(g.atlas_without_definition["constant"], 1);
    assert!(check_root(&m, None).is_ok());
    assert!(check_mapping(&m, None).is_ok());
}

#[test]
fn derives_import_and_call_truth() {
    let ix = index();
    let r = repo();
    let m = map_index(&ix, &r);
    let truth = derive(&ix, &m, &r, None);
    let t = &truth[&LangGroup::Rust];
    assert!(t.imports_available);
    // a imports b (through `b/`, `helper` and `Thing`, the second on the
    // statement's continuation line); `crate/` is a path prefix, not the
    // module the statement names, so there is no a -> c.
    let imports: Vec<_> = t.imports.keys().copied().collect();
    assert_eq!(imports, vec![(id(1), id(2))]);
    // main -> helper (4), main -> run (5), a.rs -> unused (9, top level),
    // helper -> unused (b:2). Not: helper on the import line 1, the
    // recursive main (5:10), the field, the std method, the local.
    let calls: Vec<_> = t.calls.keys().copied().collect();
    assert_eq!(
        calls,
        vec![
            (id(1), id(30)),
            (id(10), id(20)),
            (id(10), id(22)),
            (id(20), id(30)),
        ]
    );
    assert_eq!(t.calls[&(id(1), id(30))].line, 9);
    // `generated` is a method of the repository with no Atlas node.
    assert_eq!(t.calls_not_comparable, 1);
}

#[test]
fn scores_by_hand() {
    let ix = index();
    let r = repo();
    let m = map_index(&ix, &r);
    let truth = derive(&ix, &m, &r, None);
    let c = compare(&r, &m, &truth, &edges());
    let calls = c.scores[&(LangGroup::Rust, EdgeKind::Calls)];
    // Resolved or better: main->helper, helper->unused (Exact), main->unused.
    assert_eq!(calls.truth, 4);
    assert_eq!(calls.truth_not_comparable, 1);
    assert_eq!(calls.atlas, [3, 4, 4]);
    assert_eq!(calls.tp, [2, 3, 3]);
    assert_eq!(calls.atlas_not_comparable, 1);
    assert_eq!(calls.precision(0), Some(2.0 / 3.0));
    assert_eq!(calls.recall(0), Some(0.5));
    assert_eq!(calls.precision(1), Some(0.75));
    assert_eq!(calls.recall(1), Some(0.75));
    let imports = c.scores[&(LangGroup::Rust, EdgeKind::Imports)];
    assert_eq!(imports.truth, 1);
    assert_eq!(imports.atlas, [1, 2, 2]);
    assert_eq!(imports.tp, [1, 1, 1]);
    assert_eq!(imports.precision(0), Some(1.0));
    assert_eq!(imports.recall(0), Some(1.0));
    assert_eq!(imports.precision(1), Some(0.5));

    let misses = &c.misses[&(LangGroup::Rust, EdgeKind::Calls)];
    let shown: Vec<_> = misses
        .iter()
        .map(|m| {
            (
                m.false_positive,
                m.path.as_str(),
                m.line,
                m.src.as_str(),
                m.dst.as_str(),
                m.confidence,
            )
        })
        .collect();
    assert_eq!(
        shown,
        vec![
            (
                false,
                "src/a.rs",
                5,
                "src/a.rs::main",
                "src/b.rs::run",
                Some(Confidence::Likely)
            ),
            (
                true,
                "src/a.rs",
                7,
                "src/a.rs::main",
                "src/c.rs::unused",
                Some(Confidence::Resolved)
            ),
            (false, "src/a.rs", 9, "src/a.rs", "src/c.rs::unused", None),
        ]
    );
    assert!(c.misses[&(LangGroup::Rust, EdgeKind::Imports)].is_empty());
}

#[test]
fn no_edges_gives_recall_zero_and_no_precision() {
    let ix = index();
    let r = repo();
    let m = map_index(&ix, &r);
    let truth = derive(&ix, &m, &r, None);
    let c = compare(&r, &m, &truth, &[]);
    for kind in [EdgeKind::Calls, EdgeKind::Imports] {
        let s = c.scores[&(LangGroup::Rust, kind)];
        assert_eq!(s.precision(0), None);
        assert_eq!(s.recall(0), Some(0.0));
    }
}

#[test]
fn without_import_lines_there_is_no_import_score() {
    let ix = index();
    let mut r = repo();
    for f in &mut r.files {
        f.import_spans = None;
    }
    let m = map_index(&ix, &r);
    let truth = derive(&ix, &m, &r, None);
    let t = &truth[&LangGroup::Rust];
    assert!(!t.imports_available);
    assert!(t.imports.is_empty());
    // The import-line reference to helper now counts as a call from a.rs.
    assert!(t.calls.contains_key(&(id(1), id(20))));
    let c = compare(&r, &m, &truth, &edges());
    assert!(!c.scores.contains_key(&(LangGroup::Rust, EdgeKind::Imports)));
}

#[test]
fn left_out_files_give_no_truth_and_no_comparable_edges() {
    let ix = index();
    let mut r = repo();
    r.files[0].skip = true;
    let m = map_index(&ix, &r);
    // Still matched for the root check.
    assert_eq!(m.groups[&LangGroup::Rust].docs_matched, 3);
    assert!(check_root(&m, None).is_ok());
    let truth = derive(&ix, &m, &r, None);
    let t = &truth[&LangGroup::Rust];
    assert!(t.imports.is_empty());
    let calls: Vec<_> = t.calls.keys().copied().collect();
    assert_eq!(calls, vec![(id(20), id(30))]);
    let c = compare(&r, &m, &truth, &edges());
    let s = c.scores[&(LangGroup::Rust, EdgeKind::Calls)];
    assert_eq!(s.atlas, [1, 1, 1]);
    assert_eq!(s.atlas_not_comparable, 4);
}

#[test]
fn language_filter() {
    let ix = index();
    let r = repo();
    let m = map_index(&ix, &r);
    assert!(derive(&ix, &m, &r, Some(LangGroup::Python)).is_empty());
    assert_eq!(
        check_root(&m, Some(LangGroup::Python)),
        Err(Refusal::NoDocuments)
    );
    assert_eq!(derive(&ix, &m, &r, Some(LangGroup::Rust)).len(), 1);
}

#[test]
fn refuses_an_index_of_another_repository() {
    let mut d = docs();
    for (i, x) in d.iter_mut().enumerate() {
        x.relative_path = format!("other/{i}.rs");
    }
    let ix = ScipIndex::from_documents(&meta(), d.iter()).unwrap();
    let m = map_index(&ix, &repo());
    let err = check_root(&m, None).unwrap_err();
    assert!(matches!(
        err,
        Refusal::RootMismatch {
            docs: 3,
            matched: 0,
            ..
        }
    ));
    let msg = err.to_string();
    assert!(
        msg.contains("root mismatch") && msg.contains("other/0.rs"),
        "{msg}"
    );
}

#[test]
fn refuses_a_store_of_another_repository() {
    let ix = index();
    let mut r = repo();
    for f in &mut r.files {
        for s in &mut f.symbols {
            s.name = format!("{}_x", s.name);
        }
    }
    let m = map_index(&ix, &r);
    let err = check_mapping(&m, None).unwrap_err();
    assert_eq!(
        err,
        Refusal::LowMapping {
            group: LangGroup::Rust,
            defs: 5,
            mapped: 0
        }
    );
    assert!(err.to_string().contains("mapping too low"));
}

#[test]
fn name_check_catches_a_shifted_file() {
    let ix = index();
    let a = b"use crate::b::{helper,\n    Thing};\nfn main() {\n".to_vec();
    let b = b"pub fn helper() {\n  unused();\n}\n\npub struct Thing {\n    field: u8,\n}\n\nimpl Thing {\n    fn run() {}\n}\n\nmacro_rules! m { () => { fn generated() {} } }\n".to_vec();
    let c = b"pub fn unused() {}\n".to_vec();
    let texts = [a.clone(), b.clone(), c.clone()];
    let ok = check_names(&ix, |i| texts.get(i).map(|t| t.as_slice()));
    // main, helper, Thing, field, run, generated, unused.
    assert_eq!((ok.checked, ok.matched), (7, 7));
    assert!(check_stale(ok).is_ok());
    let shifted: Vec<Vec<u8>> = texts
        .iter()
        .map(|t| [b"\n".as_slice(), t].concat())
        .collect();
    let bad = check_names(&ix, |i| shifted.get(i).map(|t| t.as_slice()));
    assert!(bad.matched < bad.checked);
    let err = check_stale(bad).unwrap_err();
    assert!(err.to_string().contains("another commit"), "{err}");
}

#[test]
fn import_spans_follow_open_brackets() {
    let text = b"use a::{\n    b,\n    c,\n};\nuse d;\nfrom x import (\n  y)\nimport z, \\\n  w\nfn f() {}\n";
    assert_eq!(
        import_spans(text, &[1, 5, 6, 8]),
        vec![(1, 4), (5, 5), (6, 7), (8, 9)]
    );
    // Brackets in comments and strings do not open a statement.
    let text =
        b"from foo import bar  # see (docs\nx = f(1)\nimport \"(\" as q\nimport a // {\ny()\n";
    assert_eq!(import_spans(text, &[1, 3, 4]), vec![(1, 1), (3, 3), (4, 4)]);
    // An unclosed bracket stops before the next import.
    assert_eq!(
        import_spans(b"use a::{\nb\nuse c;\n", &[1, 3]),
        vec![(1, 2), (3, 3)]
    );
    // Unclosed to the end of the file, a line out of range, duplicates.
    assert_eq!(
        import_spans(b"use a::{\nb", &[1, 1, 9]),
        vec![(1, 2), (9, 9)]
    );
}

fn tempdir() -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "atlas-scip-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn fixture(lang: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scip")
        .join(lang)
}

#[test]
fn reads_the_fixture_indexes() {
    let cases = [
        ("rust", "rust-analyzer", Encoding::Utf8, 3),
        ("typescript", "scip-typescript", Encoding::Utf16, 3),
        ("python", "scip-python", Encoding::Unspecified, 3),
    ];
    for (lang, tool, enc, docs) in cases {
        let dir = fixture(lang);
        let ix = ScipIndex::read(&dir.join("index.scip"), scip::DEFAULT_MAX_BYTES).unwrap();
        assert_eq!(ix.meta.tool_name, tool);
        assert_eq!(ix.meta.project_root, "file:///fixture");
        assert_eq!(ix.docs.len(), docs, "{lang}");
        assert!(ix.docs.iter().all(|d| d.encoding == enc), "{lang}");
        // Every definition's name is on its line of the committed source.
        let texts: Vec<Option<Vec<u8>>> = ix
            .docs
            .iter()
            .map(|d| std::fs::read(dir.join(&d.path)).ok())
            .collect();
        assert!(texts.iter().all(Option::is_some), "{lang}");
        let c = check_names(&ix, |i| texts[i].as_deref());
        assert!(c.checked > 0, "{lang}");
        assert_eq!(c.matched, c.checked, "{lang}");
    }
}

#[test]
fn rust_fixture_module_symbols_are_files() {
    let dir = fixture("rust");
    let ix = ScipIndex::read(&dir.join("index.scip"), scip::DEFAULT_MAX_BYTES).unwrap();
    let paths: Vec<_> = ix.docs.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, ["src/lib.rs", "src/shape.rs", "src/util.rs"]);
    let files = paths
        .iter()
        .enumerate()
        .map(|(i, p)| AtlasFile {
            id: id(i as i64 + 1),
            path: p.to_string(),
            lang: Lang::Rust,
            symbols: vec![],
            import_spans: Some(vec![]),
            skip: false,
        })
        .collect();
    let m = map_index(&ix, &AtlasRepo { files });
    let target = |name: &str| {
        let i = ix
            .symbols
            .iter()
            .position(|s| s.text.ends_with(name) && scip::is_module(s))
            .unwrap();
        m.target[i]
    };
    assert_eq!(target("fixture-rs 0.1.0 crate/"), Target::File(0));
    assert_eq!(target(" shape/"), Target::File(1));
    assert_eq!(target(" util/"), Target::File(2));
}

/// Current resident memory in bytes (Linux only).
fn rss() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let l = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    Some(l.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
}

/// Read, map, derive and compare on a synthetic index about the size of
/// django's (#307: 2,921 documents, 773,779 occurrences, 82 MB):
/// `cargo test --release -p atlas-resolve --test scip measure_large_index -- --ignored --nocapture`
#[test]
#[ignore]
fn measure_large_index() {
    use protobuf::Message;
    const DOCS: usize = 3_000;
    const FUNCS: usize = 40;
    const REFS: usize = 220;
    let pkg = "scip-python python bigproject 6.1.4 ";
    let mut files = Vec::with_capacity(DOCS);
    let mut documents = Vec::with_capacity(DOCS);
    let mut next = 1i64;
    let mut seed = 7u64;
    let mut rnd = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for d in 0..DOCS {
        let path = format!("pkg{}/sub{}/module_{d}.py", d % 17, d % 5);
        let module = format!("`pkg{}.sub{}.module_{d}`", d % 17, d % 5);
        let mut occs = vec![occ_full(1, 0, &format!("{pkg}{module}/__init__:"), true)];
        let mut symbols = Vec::new();
        for f in 0..FUNCS {
            let line = 10 + f as i32 * 20;
            occs.push(occ_full(
                line,
                4,
                &format!("{pkg}{module}/function_number_{f}()."),
                true,
            ));
            symbols.push(AtlasSymbol {
                id: id(next),
                name: format!("function_number_{f}"),
                kind: Some(SymbolKind::Function),
                start_line: line as u32,
                end_line: line as u32 + 19,
            });
            next += 1;
        }
        for r in 0..REFS {
            let (td, tf) = (rnd(DOCS), rnd(FUNCS));
            let tm = format!("`pkg{}.sub{}.module_{td}`", td % 17, td % 5);
            let line = if r < 5 {
                2 + r as i32
            } else {
                11 + rnd(FUNCS * 20 - 2) as i32
            };
            occs.push(occ_full(
                line,
                8,
                &format!("{pkg}{tm}/function_number_{tf}()."),
                false,
            ));
        }
        let mut doc = Document::new();
        doc.relative_path = path.clone();
        doc.occurrences = occs;
        documents.push(doc);
        files.push(AtlasFile {
            id: id(next),
            path,
            lang: Lang::Python,
            symbols,
            import_spans: Some(vec![(2, 6)]),
            skip: false,
        });
        next += 1;
    }
    let mut ix = ::scip::types::Index::new();
    ix.metadata = MessageField::some(meta());
    ix.documents = documents;
    let dir = tempdir();
    let path = dir.join("big.scip");
    std::fs::write(&path, ix.write_to_bytes().unwrap()).unwrap();
    drop(ix);
    let size = std::fs::metadata(&path).unwrap().len();
    let before = rss();
    let t = std::time::Instant::now();
    let index = ScipIndex::read(&path, scip::DEFAULT_MAX_BYTES).unwrap();
    let read_s = t.elapsed().as_secs_f64();
    let after_read = rss();
    let repo = AtlasRepo { files };
    let t = std::time::Instant::now();
    let map = map_index(&index, &repo);
    let truth = derive(&index, &map, &repo, None);
    let c = compare(&repo, &map, &truth, &[]);
    let rest_s = t.elapsed().as_secs_f64();
    let t = &truth[&LangGroup::Python];
    println!(
        "index {size} bytes, {} documents, {} occurrences: read {read_s:.2} s, map+derive+compare {rest_s:.2} s; truth calls {}, imports {}; resident before reading {} MB, after reading {} MB, after comparing {} MB",
        index.docs.len(),
        index.occurrences(),
        t.calls.len(),
        t.imports.len(),
        before.map_or(0, |b| b >> 20),
        after_read.map_or(0, |b| b >> 20),
        rss().map_or(0, |b| b >> 20),
    );
    assert_eq!(c.scores[&(LangGroup::Python, EdgeKind::Calls)].tp[0], 0);
    // What an open session keeps of the import (#457): every document's
    // Exact edges and sites, counted as `atlas-index`'s `ScipLive::bytes`
    // counts them (vector capacities plus 64 bytes per file, and the map's
    // entry).
    let t = std::time::Instant::now();
    let impls = scip::import::implementations_by_doc(&index, &map);
    let (mut kept, mut edges, mut sites) = (0usize, 0usize, 0usize);
    for di in 0..index.docs.len() {
        let im = impls.get(&(di as u32)).cloned().unwrap_or_default();
        let f = scip::import::scip_edges(&index, &map, &repo, di as u32, di as u32, &im);
        edges += f.edges.edges.len();
        sites += f.edges.sites.len();
        kept += f.edges.edges.capacity() * std::mem::size_of::<atlas_resolve::core::EdgeOut>()
            + f.edges.sites.capacity() * std::mem::size_of::<atlas_resolve::core::SiteOut>()
            + 64
            + std::mem::size_of::<(atlas_core::NodeId, atlas_resolve::core::FileEdges)>();
    }
    println!(
        "kept plan: {edges} Exact edges, {sites} sites over {} files: about {:.1} MB, built in {:.2} s",
        index.docs.len(),
        kept as f64 / (1 << 20) as f64,
        t.elapsed().as_secs_f64(),
    );
    std::fs::remove_dir_all(dir).ok();
}

fn occ_full(line: i32, col: i32, sym: &str, def: bool) -> Occurrence {
    let mut o = Occurrence::new();
    o.range = vec![line - 1, col, col + 10];
    o.symbol = sym.to_string();
    o.symbol_roles = if def { 1 } else { 8 };
    o
}

/// scip-typescript names an object-literal property `<name><n>` as a meta
/// descriptor (`title0:`); the name check accepts that form, still refuses a
/// shifted file, and does not strip digits from other kinds of name.
#[test]
fn name_check_accepts_scip_typescript_numbered_names() {
    const TS: &str = "scip-typescript npm app 1.0.0 ";
    let d = |line: i32, s: &str| occ(line, 0, &format!("{TS}src/`a.ts`/{s}"), true);
    let mut dd = doc(
        "src/a.ts",
        vec![
            d(1, "title0:"),
            d(2, "title1:"),
            d(3, "x1."),
            d(4, "count2()."),
            d(5, "v3."),
        ],
    );
    dd.language = "typescript".into();
    let ix = ScipIndex::from_documents(&meta(), [dd.clone()].iter()).unwrap();
    let text =
        b"const o = { title: 1,\n title: 2,\n let x1 = 0;\n function count2() {}\n v = 1\n max\n"
            .to_vec();
    let ok = check_names(&ix, |_| Some(text.as_slice()));
    assert_eq!((ok.checked, ok.matched), (5, 4));
    // scip-typescript 0.6.2 writes the language capitalised (#406).
    for lang in ["TypeScript", "TypeScriptReact", "JavaScriptReact"] {
        let mut d2 = dd.clone();
        d2.language = lang.into();
        let ix2 = ScipIndex::from_documents(&meta(), [d2].iter()).unwrap();
        let c = check_names(&ix2, |_| Some(text.as_slice()));
        assert_eq!((c.checked, c.matched), (5, 4), "{lang}");
    }
    // The term `v3` is not stripped: only meta names are.
    let shifted = [b"\n".as_slice(), &text].concat();
    let bad = check_names(&ix, |_| Some(shifted.as_slice()));
    // Only `title1` still lands on a line with `title` (the first property).
    assert_eq!(bad.matched, 1);
}
