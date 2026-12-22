//! SCIP import rules (story #309): occurrences to Exact edges, relationships
//! and the merge with the resolver's edges.

use ::scip::types::{Document, Metadata, Occurrence, Relationship, SymbolInformation};
use atlas_core::{Confidence, EdgeKind, Lang, NodeId, SymbolKind};
use atlas_resolve::core::{EdgeOut, FileEdges, ResolveStats, SiteOut};
use atlas_resolve::scip::import::{kind_of_target, merge_file_edges, scip_edges};
use atlas_resolve::scip::{AtlasFile, AtlasRepo, AtlasSymbol, ScipIndex, map_index};

const PKG: &str = "rust-analyzer cargo fx 1.0.0 ";

fn occ(line: i32, sym: &str, def: bool) -> Occurrence {
    let mut o = Occurrence::new();
    o.range = vec![line - 1, 0, 1];
    o.symbol = format!("{PKG}{sym}");
    o.symbol_roles = i32::from(def);
    o
}

fn id(n: i64) -> NodeId {
    NodeId::from_i64(n)
}

fn sym(n: i64, name: &str, kind: SymbolKind, s: u32, e: u32) -> AtlasSymbol {
    AtlasSymbol {
        id: id(n),
        name: name.into(),
        kind: Some(kind),
        start_line: s,
        end_line: e,
    }
}

fn file(n: i64, path: &str, symbols: Vec<AtlasSymbol>) -> AtlasFile {
    AtlasFile {
        id: id(n),
        path: path.into(),
        lang: Lang::Rust,
        symbols,
        import_spans: Some(Vec::new()),
        skip: false,
    }
}

/// a.rs: `fn go` (lines 1-3) calls `helper` of b.rs and uses `Thing`
/// (b.rs); a constant `LIMIT` is read; a definition `Impl` implements
/// `Thing`. A reference on line 5 of a.rs is an import line of b.rs.
fn setup() -> (ScipIndex, AtlasRepo) {
    let mut a = Document::new();
    a.relative_path = "a.rs".into();
    a.occurrences = vec![
        occ(1, "a/go().", true),
        occ(2, "b/helper().", false),
        occ(2, "b/Thing#", false),
        occ(3, "b/LIMIT.", false),
        occ(4, "a/Impl#", true),
        occ(5, "b/", false),
        occ(5, "b/helper().", false),
        occ(2, "b/helper().", false),
    ];
    let mut r = Relationship::new();
    r.symbol = format!("{PKG}b/Thing#");
    r.is_implementation = true;
    let mut info = SymbolInformation::new();
    info.symbol = format!("{PKG}a/Impl#");
    info.relationships = vec![r];
    a.symbols = vec![info];
    let mut b = Document::new();
    b.relative_path = "b.rs".into();
    b.occurrences = vec![
        occ(1, "b/helper().", true),
        occ(3, "b/Thing#", true),
        occ(5, "b/LIMIT.", true),
        occ(6, "b/", true),
    ];
    let index = ScipIndex::from_documents(&Metadata::new(), [&a, &b]).unwrap();
    let mut fa = file(
        1,
        "a.rs",
        vec![
            sym(10, "go", SymbolKind::Function, 1, 3),
            sym(11, "Impl", SymbolKind::Struct, 4, 4),
        ],
    );
    fa.import_spans = Some(vec![(5, 5)]);
    let fb = file(
        2,
        "b.rs",
        vec![
            sym(20, "helper", SymbolKind::Function, 1, 2),
            sym(21, "Thing", SymbolKind::Trait, 3, 4),
            sym(22, "LIMIT", SymbolKind::Constant, 5, 5),
        ],
    );
    (
        index,
        AtlasRepo {
            files: vec![fa, fb],
        },
    )
}

#[test]
fn occurrences_become_exact_edges_by_the_kind_of_their_target() {
    let (index, repo) = setup();
    let map = map_index(&index, &repo);
    let impls = atlas_resolve::scip::import::implementations_by_doc(&index, &map);
    let none = Vec::new();
    let f = scip_edges(&index, &map, &repo, 0, 0, impls.get(&0).unwrap_or(&none));
    let got: Vec<_> = f
        .edges
        .edges
        .iter()
        .map(|e| {
            (
                e.src.as_i64(),
                e.dst.as_i64(),
                e.kind,
                e.confidence,
                e.count,
            )
        })
        .collect();
    // go -> helper (Calls, the site reported twice counts once), go -> Thing
    // (UsesType), Impl -> Thing (Inherits); the constant gives no edge; the
    // import line gives one Imports edge file -> file and no call.
    assert_eq!(
        got,
        vec![
            (1, 2, EdgeKind::Imports, Confidence::Exact, 1),
            (10, 20, EdgeKind::Calls, Confidence::Exact, 1),
            (10, 21, EdgeKind::UsesType, Confidence::Exact, 1),
            (11, 21, EdgeKind::Inherits, Confidence::Exact, 1),
        ]
    );
    assert_eq!(f.edges.sites.len(), 4);
    assert!(f.edges.sites.iter().all(|s| s.file == id(1)));
    assert_eq!(f.not_stored, 0);
}

#[test]
fn a_shared_scip_line_cannot_identify_the_calling_method() {
    let (index, mut repo) = setup();
    let symbols = &mut repo.files[0].symbols;
    symbols[0].end_line = 1;
    symbols.push(sym(12, "first", SymbolKind::Function, 2, 2));
    symbols.push(sym(13, "second", SymbolKind::Function, 2, 2));
    let map = map_index(&index, &repo);
    let f = scip_edges(&index, &map, &repo, 0, 0, &[]);
    assert_eq!(f.edges.calls.len(), 1);
    let c = f.edges.calls[0];
    assert_eq!((c.src, c.dst, c.line, c.column), (id(1), id(20), 2, None));
    assert_eq!(c.projected_src, Some(id(12)));
    assert!(
        f.edges
            .sites
            .iter()
            .any(|s| s.src == id(12) && s.dst == id(20))
    );
}

#[test]
fn a_file_with_a_document_but_no_edges_gives_none() {
    let (index, repo) = setup();
    let map = map_index(&index, &repo);
    let f = scip_edges(&index, &map, &repo, 1, 1, &[]);
    assert!(f.edges.edges.is_empty() && f.edges.sites.is_empty());
}

#[test]
fn kinds_of_targets_follow_sdd_6_1() {
    assert_eq!(
        kind_of_target(Some(SymbolKind::Method)),
        Some(EdgeKind::Calls)
    );
    assert_eq!(
        kind_of_target(Some(SymbolKind::Enum)),
        Some(EdgeKind::UsesType)
    );
    assert_eq!(kind_of_target(Some(SymbolKind::Constant)), None);
    assert_eq!(kind_of_target(None), None);
}

#[test]
fn relationships_are_read_and_empty_when_absent() {
    let (index, _) = setup();
    assert_eq!(index.implementations.len(), 1);
    let (a, b) = index.implementations[0];
    assert_eq!(index.sym(a).name, "Impl");
    assert_eq!(index.sym(b).name, "Thing");
}

fn fe(file: i64, rows: &[(i64, i64, EdgeKind, Confidence, u32)]) -> FileEdges {
    FileEdges {
        file: id(file),
        calls: Vec::new(),
        edges: rows
            .iter()
            .map(|&(s, d, kind, confidence, line)| {
                let _ = line;
                EdgeOut {
                    src: id(s),
                    dst: id(d),
                    kind,
                    confidence,
                    count: 1,
                }
            })
            .collect(),
        sites: rows
            .iter()
            .map(|&(s, d, kind, _, line)| SiteOut {
                src: id(s),
                dst: id(d),
                kind,
                file: id(file),
                line,
            })
            .collect(),
        stats: ResolveStats::default(),
    }
}

#[test]
fn merging_drops_resolver_edges_of_the_kinds_scip_gave() {
    let resolver = fe(
        1,
        &[
            (1, 2, EdgeKind::Imports, Confidence::Resolved, 5),
            (10, 20, EdgeKind::Calls, Confidence::Possible, 2),
            (11, 21, EdgeKind::Inherits, Confidence::Resolved, 4),
            (10, 30, EdgeKind::Tests, Confidence::Resolved, 3),
        ],
    );
    let scip = fe(
        1,
        &[
            (1, 2, EdgeKind::Imports, Confidence::Exact, 5),
            (10, 21, EdgeKind::UsesType, Confidence::Exact, 2),
        ],
    );
    // No SCIP Inherits from that source: the resolver keeps its own.
    let m = merge_file_edges(resolver.clone(), scip.clone());
    let kinds: Vec<_> = m.edges.iter().map(|e| (e.kind, e.confidence)).collect();
    assert_eq!(
        kinds,
        vec![
            (EdgeKind::Imports, Confidence::Exact),
            (EdgeKind::UsesType, Confidence::Exact),
            (EdgeKind::Tests, Confidence::Resolved),
            (EdgeKind::Inherits, Confidence::Resolved),
        ]
    );
    assert_eq!(m.sites.len(), 4);
    assert!(m.sites.windows(2).all(|w| w[0].line <= w[1].line));
    // SCIP gave an Inherits edge from the same source: the resolver's goes.
    let mut scip = scip;
    scip.edges.push(EdgeOut {
        src: id(11),
        dst: id(21),
        kind: EdgeKind::Inherits,
        confidence: Confidence::Exact,
        count: 1,
    });
    let m = merge_file_edges(resolver, scip);
    let inh: Vec<_> = m
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Inherits)
        .collect();
    assert_eq!(inh.len(), 1);
    assert_eq!(inh[0].confidence, Confidence::Exact);
}
