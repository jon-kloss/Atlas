//! The overview builders on a small fixture graph (#138).

use atlas_core::{
    FileKind as CoreFileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind,
    SymbolKind,
};
use atlas_graph::{Graph, Load, NodeRow, Store};

use super::*;

const RS: &str = "pub struct Counter {\n    n: u32,\n}\n\nimpl Counter {\n    pub fn bump(\n        &mut self,\n        by: u32,\n    ) -> u32 {\n        self.n += by;\n        self.n\n    }\n}\n\npub fn free() {}\n";

fn row(id: u64, parent: Option<u64>, kind: NodeKind, name: &str, path: &str) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: parent.map(NodeId),
        kind,
        subkind: Subkind(0),
        name: name.to_owned(),
        path: RepoPath::try_from(path).unwrap(),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

fn file(id: u64, name: &str, kind: CoreFileKind, lang: Lang) -> NodeRow {
    let mut r = row(id, Some(2), NodeKind::File, name, &format!("src/{name}"));
    r.subkind = Subkind::from(kind);
    r.lang = lang;
    r.file = Some(NodeId(id));
    r
}

fn sym(
    id: u64,
    parent: u64,
    file: u64,
    name: &str,
    kind: SymbolKind,
    lines: (u32, u32),
) -> NodeRow {
    let mut r = row(id, Some(parent), NodeKind::Symbol, name, "src/a.rs");
    r.subkind = Subkind::from(kind);
    r.file = Some(NodeId(file));
    r.start_line = lines.0;
    r.end_line = lines.1;
    r
}

struct Fixture {
    dir: tempfile::TempDir,
    graph: Graph,
}

const A: u64 = 10;
const EMPTY: u64 = 11;
const LOGO: u64 = 12;
const BAD: u64 = 13;
const NOTES: u64 = 14;
const HTML: u64 = 15;
const BIG: u64 = 16;

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), RS).unwrap();
    let mut rows = vec![
        row(1, None, NodeKind::Region, "", ""),
        row(2, Some(1), NodeKind::Unit, "src", "src"),
        file(A, "a.rs", CoreFileKind::Source, Lang::Rust),
        file(EMPTY, "empty.rs", CoreFileKind::Source, Lang::Rust),
        file(LOGO, "logo.png", CoreFileKind::Asset, Lang::Other),
        file(BAD, "bad.rs", CoreFileKind::Source, Lang::Rust),
        file(NOTES, "notes.xyz", CoreFileKind::Doc, Lang::Other),
        file(HTML, "<b>x</b>.rs", CoreFileKind::Source, Lang::Rust),
        file(BIG, "big.rs", CoreFileKind::Source, Lang::Rust),
    ];
    // `bump` sits before its `impl` owner `Counter` in the list order of the
    // graph on purpose: the rows must still put it after `Counter`.
    rows.push(sym(20, A, A, "Counter", SymbolKind::Struct, (1, 3)));
    rows.push(sym(21, 20, A, "bump", SymbolKind::Method, (6, 12)));
    rows.push(sym(22, A, A, "free", SymbolKind::Function, (15, 15)));
    rows.push(sym(
        23,
        HTML,
        HTML,
        "<img src=x onerror=1>",
        SymbolKind::Function,
        (1, 2),
    ));
    for i in 0..250u64 {
        rows.push(sym(
            1000 + i,
            BIG,
            BIG,
            &format!("f{i}"),
            SymbolKind::Function,
            (i as u32 + 1, i as u32 + 1),
        ));
    }
    for r in &mut rows {
        match r.id.0 {
            BAD => r.flags = NodeFlags::PARSE_ERRORS,
            NOTES => r.flags = NodeFlags::STRUCTURE_ONLY,
            BIG => r.flags = NodeFlags::VERY_LARGE | NodeFlags::NOT_PARSED,
            _ => {}
        }
    }
    let mut store = Store::create(&dir.path().join("index.sqlite")).unwrap();
    store
        .write(|w| {
            w.upsert_nodes(&rows)?;
            w.set_metrics(&[
                (NodeId(A), MetricKey::Loc, 12.0),
                (NodeId(A), MetricKey::Bytes, RS.len() as f64),
                (NodeId(EMPTY), MetricKey::Loc, 0.0),
                (NodeId(LOGO), MetricKey::Bytes, 9000.0),
                (NodeId(BIG), MetricKey::Loc, 60000.0),
            ])
        })
        .unwrap();
    let graph = Graph::load(&store, Load::Everything).unwrap();
    Fixture { dir, graph }
}

fn file_of(f: &Fixture, id: u64) -> FileOverview {
    match overview(&f.graph, f.dir.path(), NodeId(id)).unwrap() {
        Overview::File(o) => o,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_lists_its_facts_and_symbols_with_methods_under_their_class() {
    let f = fixture();
    let o = file_of(&f, A);
    assert_eq!(o.node.name, "a.rs");
    assert_eq!(o.kind_of_file, FileKind::Source);
    assert_eq!(o.language.as_deref(), Some("Rust"));
    assert_eq!((o.lines, o.plot_cells), (Some(12), 1));
    assert!(o.bytes.is_some() && o.badges.is_empty());
    assert_eq!(
        o.lens_values,
        vec![LensValue {
            lens: LensId::Size,
            value: 12.0,
            class: None,
        }]
    );
    let rows: Vec<_> = o
        .symbols
        .iter()
        .map(|r| (r.name.as_str(), r.depth, r.subkind.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Counter", 0, "struct"),
            ("bump", 1, "method"),
            ("free", 0, "function")
        ]
    );
    assert_eq!(o.symbols_total, 3);
}

#[test]
fn a_file_without_symbols_is_plain() {
    let f = fixture();
    let o = file_of(&f, EMPTY);
    assert!(o.symbols.is_empty() && o.symbols_total == 0);
    assert_eq!(o.lines, Some(0));
}

#[test]
fn an_asset_has_bytes_and_no_lines() {
    let f = fixture();
    let o = file_of(&f, LOGO);
    assert_eq!(
        (o.kind_of_file, o.lines, o.bytes),
        (FileKind::Asset, None, Some(9000))
    );
    assert_eq!(o.language, None);
    // 9,000 bytes: bucket 1, a 2 x 2 plot.
    assert_eq!(o.plot_cells, 2);
    assert_eq!(o.lens_values[0].value, 9000.0);
}

#[test]
fn flags_become_badges() {
    let f = fixture();
    assert_eq!(file_of(&f, BAD).badges, [Badge::ParseProblem]);
    assert_eq!(file_of(&f, NOTES).badges, [Badge::StructureOnly]);
    assert_eq!(file_of(&f, NOTES).language, None);
    assert_eq!(file_of(&f, NOTES).kind_of_file, FileKind::Doc);
    assert_eq!(
        file_of(&f, BIG).badges,
        [Badge::VeryLarge, Badge::NotParsedTooLarge]
    );
}

#[test]
fn inline_symbols_are_capped_and_the_rest_come_from_the_list() {
    let f = fixture();
    let o = file_of(&f, BIG);
    assert_eq!((o.symbols.len(), o.symbols_total), (INLINE_SYMBOLS, 250));
    assert_eq!(o.plot_cells, 8);
    let all = list_symbols(&f.graph, NodeId(BIG)).unwrap();
    assert_eq!(all.len(), 250);
    assert_eq!(all[0].name, "f0");
    assert_eq!(all[249].name, "f249");
    assert_eq!(all[..INLINE_SYMBOLS], o.symbols[..]);
}

#[test]
fn html_in_names_stays_text() {
    let f = fixture();
    let o = file_of(&f, HTML);
    assert_eq!(o.node.name, "<b>x</b>.rs");
    assert_eq!(o.symbols[0].name, "<img src=x onerror=1>");
}

#[test]
fn a_symbol_has_its_signature_file_and_parent() {
    let f = fixture();
    let Overview::Symbol(s) = overview(&f.graph, f.dir.path(), NodeId(21)).unwrap() else {
        panic!("not a symbol");
    };
    assert_eq!(s.subkind, "method");
    assert_eq!(
        s.signature.as_deref(),
        Some("pub fn bump( &mut self, by: u32, ) -> u32")
    );
    assert_eq!((s.start_line, s.end_line), (6, 12));
    assert_eq!(s.file.name, "a.rs");
    assert_eq!(s.parent.unwrap().name, "Counter");
    let Overview::Symbol(top) = overview(&f.graph, f.dir.path(), NodeId(22)).unwrap() else {
        panic!("not a symbol");
    };
    assert!(top.parent.is_none());
    assert_eq!(top.signature.as_deref(), Some("pub fn free()"));
}

#[test]
fn the_signature_is_none_when_the_file_changed_or_is_gone() {
    let f = fixture();
    std::fs::write(f.dir.path().join("src/a.rs"), "// moved\n".repeat(20)).unwrap();
    let Overview::Symbol(s) = overview(&f.graph, f.dir.path(), NodeId(21)).unwrap() else {
        panic!("not a symbol");
    };
    assert_eq!(s.signature, None);
    std::fs::remove_file(f.dir.path().join("src/a.rs")).unwrap();
    let Overview::Symbol(s) = overview(&f.graph, f.dir.path(), NodeId(21)).unwrap() else {
        panic!("not a symbol");
    };
    assert_eq!(s.signature, None);
}

#[test]
fn other_nodes_and_unknown_ids_are_not_found() {
    let f = fixture();
    for id in [1, 2, 999_999] {
        let e = overview(&f.graph, f.dir.path(), NodeId(id)).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound, "{id}");
    }
    assert_eq!(
        list_symbols(&f.graph, NodeId(2)).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        list_symbols(&f.graph, NodeId(21)).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn long_signatures_are_cut_and_whitespace_collapsed() {
    assert_eq!(clean_signature("fn  a(\n   b: u8,\n)"), "fn a( b: u8, )");
    let long = format!("fn {}", "x".repeat(400));
    let cut = clean_signature(&long);
    assert_eq!(cut.chars().count(), SIGNATURE_MAX_CHARS);
    assert!(cut.ends_with('…'));
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_root_gives_no_signature() {
    let f = fixture();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("a.rs"), RS).unwrap();
    std::fs::remove_file(f.dir.path().join("src/a.rs")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("a.rs"), f.dir.path().join("src/a.rs")).unwrap();
    let Overview::Symbol(s) = overview(&f.graph, f.dir.path(), NodeId(21)).unwrap() else {
        panic!("not a symbol");
    };
    assert_eq!(s.signature, None);
}

// ---- containers (#139) ------------------------------------------------

mod containers_tests {
    use super::*;
    use crate::repo::overview::containers::{
        Aggregates, container_overview, ranked_files, repo_overview,
    };
    use atlas_api::LensId;
    use atlas_api::overview::{FileKind as ApiKind, Overview};

    // region 1 > unit 2 "app" > module 3 "src" (files a, b) > module 4 "src/deep"
    // (file c); unit 2 has file d (an asset); unit 5 "lib" has file e.
    fn graph() -> Graph {
        graph_with(&[])
    }

    /// [`graph`] with `extra` metric rows.
    fn graph_with(extra: &[(NodeId, MetricKey, f64)]) -> Graph {
        let dir = tempfile::tempdir().unwrap();
        let mk = |id: u64, parent: u64, name: &str, path: &str, kind: CoreFileKind, lang: Lang| {
            let mut r = row(id, Some(parent), NodeKind::File, name, path);
            r.subkind = Subkind::from(kind);
            r.lang = lang;
            r.file = Some(NodeId(id));
            r
        };
        let rows = vec![
            row(1, None, NodeKind::Region, "", ""),
            row(2, Some(1), NodeKind::Unit, "app", "app"),
            row(3, Some(2), NodeKind::Module, "src", "app/src"),
            row(4, Some(3), NodeKind::Module, "deep", "app/src/deep"),
            row(5, Some(1), NodeKind::Unit, "lib", "lib"),
            mk(
                10,
                3,
                "a.rs",
                "app/src/a.rs",
                CoreFileKind::Source,
                Lang::Rust,
            ),
            mk(
                11,
                3,
                "b.py",
                "app/src/b.py",
                CoreFileKind::Source,
                Lang::Python,
            ),
            mk(
                12,
                4,
                "c.rs",
                "app/src/deep/c.rs",
                CoreFileKind::Test,
                Lang::Rust,
            ),
            mk(
                13,
                2,
                "logo.png",
                "app/logo.png",
                CoreFileKind::Asset,
                Lang::Other,
            ),
            mk(14, 5, "e.rs", "lib/e.rs", CoreFileKind::Source, Lang::Rust),
            mk(
                15,
                3,
                "z.rs",
                "app/src/z.rs",
                CoreFileKind::Source,
                Lang::Rust,
            ),
        ];
        let mut store = Store::create(&dir.path().join("index.sqlite")).unwrap();
        store
            .write(|w| {
                w.upsert_nodes(&rows)?;
                w.set_metrics(&[
                    (NodeId(10), MetricKey::Loc, 100.0),
                    (NodeId(11), MetricKey::Loc, 40.0),
                    (NodeId(12), MetricKey::Loc, 40.0),
                    (NodeId(13), MetricKey::Bytes, 9000.0),
                    (NodeId(14), MetricKey::Loc, 7.0),
                    (NodeId(15), MetricKey::Loc, 40.0),
                ])?;
                w.set_metrics(extra)
            })
            .unwrap();
        Graph::load(&store, Load::Everything).unwrap()
    }

    fn over(g: &Graph, id: u64) -> Overview {
        container_overview(g, &Aggregates::build(g), NodeId(id)).unwrap()
    }

    #[test]
    fn module_counts_are_recursive_and_lines_are_text() {
        let g = graph();
        let Overview::Module(m) = over(&g, 3) else {
            panic!()
        };
        assert_eq!((m.files, m.lines.as_str()), (4, "220"));
        assert_eq!(m.child_modules.len(), 1);
        assert_eq!(m.child_modules[0].name, "deep");
        let Overview::Module(d) = over(&g, 4) else {
            panic!()
        };
        assert_eq!(
            (d.files, d.lines.as_str(), d.child_modules_total),
            (1, "40", 0)
        );
    }

    #[test]
    fn unit_has_languages_most_lines_first() {
        let g = graph();
        let Overview::Unit(u) = over(&g, 2) else {
            panic!()
        };
        assert_eq!((u.files, u.lines.as_str(), u.modules), (5, "220", 2));
        let langs: Vec<_> = u
            .languages
            .iter()
            .map(|l| (l.name.as_str(), l.files, l.lines.as_str()))
            .collect();
        assert_eq!(
            langs,
            [("Rust", 3, "180"), ("Python", 1, "40"), ("Other", 1, "0")]
        );
    }

    #[test]
    fn languages_without_a_name_are_one_other_row() {
        let g = graph();
        let Overview::Region(r) = over(&g, 1) else {
            panic!()
        };
        let others = r.languages.iter().filter(|l| l.name == "Other").count();
        assert_eq!(others, 1);
    }

    #[test]
    fn region_lists_units_and_repo_shape_counts_everything() {
        let g = graph();
        let Overview::Region(r) = over(&g, 1) else {
            panic!()
        };
        assert_eq!((r.units_total, r.files, r.lines.as_str()), (2, 6, "227"));
        assert_eq!(
            r.units.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(),
            ["app", "lib"]
        );
        let Overview::Repo(o) = repo_overview(&Aggregates::build(&g), "demo".into()) else {
            panic!()
        };
        assert_eq!(
            (o.name.as_str(), o.files, o.lines.as_str(), o.units),
            ("demo", 6, "227", 2)
        );
        let kinds: Vec<_> = o.kinds.iter().map(|k| (k.kind, k.files)).collect();
        assert_eq!(
            kinds,
            [
                (ApiKind::Source, 4),
                (ApiKind::Test, 1),
                (ApiKind::Asset, 1)
            ]
        );
    }

    #[test]
    fn files_and_symbols_are_not_containers() {
        let g = graph();
        let agg = Aggregates::build(&g);
        assert!(container_overview(&g, &agg, NodeId(10)).is_err());
        assert!(container_overview(&g, &agg, NodeId(999)).is_err());
        assert!(ranked_files(&g, Some(NodeId(10)), LensId::Size).is_err());
    }

    #[test]
    fn block_map_includes_files_beyond_the_overview_without_changing_the_top_list() {
        use crate::repo::overview::containers::{TOP_LIST_MAX, ranked_for_view};

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::create(&dir.path().join("index.sqlite")).unwrap();
        let mut nodes = vec![row(1, None, NodeKind::Unit, "app", "app")];
        for i in 0..32 {
            let name = format!("item-{i:02}.rs");
            let mut file = row(
                i + 2,
                Some(1),
                NodeKind::File,
                &name,
                &format!("app/{name}"),
            );
            file.subkind = Subkind::from(CoreFileKind::Source);
            file.file = Some(file.id);
            nodes.push(file);
        }
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        let graph = Graph::load(&store, Load::Everything).unwrap();
        let (top, count) = ranked_files(&graph, None, LensId::Size).unwrap();
        let (map, total) = ranked_for_view(&graph, None, LensId::Size, None, true).unwrap();
        assert_eq!(top.len(), TOP_LIST_MAX);
        assert_eq!(count, total);
        assert_eq!(map.len(), 32);
        assert_eq!(map[31].path, "app/item-31.rs");
        assert!(map.windows(2).all(|pair| pair[0].path < pair[1].path));
    }

    #[test]
    fn ranked_without_a_container_covers_every_file() {
        let g = graph();
        let (rows, total) = ranked_files(&g, None, LensId::Size).unwrap();
        let (below, below_total) = ranked_files(&g, Some(NodeId(2)), LensId::Size).unwrap();
        // The fixture is small: the top list holds all of it, ordered as a container's list.
        assert_eq!(total as usize, rows.len());
        assert!(total >= below_total);
        assert!(rows.len() >= 5);
        assert!(below.iter().all(|b| rows.iter().any(|r| r.id == b.id)));
        assert!(rows.windows(2).all(
            |w| w[0].value > w[1].value || (w[0].value == w[1].value && w[0].path <= w[1].path)
        ));
    }

    #[test]
    fn ranked_by_size_descending_ties_by_path_and_asset_last() {
        let g = graph();
        let (rows, total) = ranked_files(&g, Some(NodeId(2)), LensId::Size).unwrap();
        assert_eq!(total, 5);
        let got: Vec<_> = rows.iter().map(|r| (r.path.as_str(), r.value)).collect();
        assert_eq!(
            got,
            [
                ("app/src/a.rs", 100.0),
                ("app/src/b.py", 40.0),
                ("app/src/deep/c.rs", 40.0),
                ("app/src/z.rs", 40.0),
                ("app/logo.png", 0.0),
            ]
        );
    }

    /// Once the connections are measured, Structure ranks by reach and
    /// Dependencies by fan-in: the lens table's height values (#444).
    #[test]
    fn graph_lenses_rank_by_their_height_value() {
        let g = graph_with(&[
            (NodeId(11), MetricKey::Reach, 3.0),
            (NodeId(15), MetricKey::Reach, 1.0),
            (NodeId(15), MetricKey::FanIn, 2.0),
        ]);
        let (rows, _) = ranked_files(&g, Some(NodeId(3)), LensId::Structure).unwrap();
        let got: Vec<_> = rows.iter().map(|r| (r.path.as_str(), r.value)).collect();
        assert_eq!(
            got[..2],
            [("app/src/b.py", 3.0), ("app/src/z.rs", 1.0)],
            "{got:?}"
        );
        let (rows, _) = ranked_files(&g, Some(NodeId(3)), LensId::Dependencies).unwrap();
        assert_eq!(
            (rows[0].path.as_str(), rows[0].value),
            ("app/src/z.rs", 2.0)
        );
    }

    #[test]
    fn blocks_keep_the_requested_equal_size_files_and_separate_height_from_colour() {
        use crate::repo::lenses::BlockSource;
        let graph = graph_with(&[
            (NodeId(11), MetricKey::Reach, 4.0),
            (NodeId(11), MetricKey::FanIn, 2.0),
            (NodeId(15), MetricKey::FanOut, 3.0),
        ]);
        let files: Vec<_> = graph
            .nodes()
            .filter(|&ix| graph.kind(ix) == NodeKind::File)
            .map(|ix| atlas_layout::model::FileIn {
                id: graph.id(ix),
                measure: atlas_layout::model::Measure::Lines(40),
                first_commit: 0,
                path: graph.path(ix).to_vec(),
            })
            .collect();
        let plan = atlas_layout::plan_tree_named(
            &files,
            &[],
            &atlas_layout::districts::Grouping::default(),
            "repository",
        );
        let layout = atlas_layout::survey(&plan.tree);
        let input = atlas_scene::from_graph::scene_input(&graph, &layout);
        let source = BlockSource {
            graph: graph.into(),
            input: input.into(),
            custom: None,
        };
        let ids = [NodeId(15), NodeId(11)];
        let rows = |lens| {
            source
                .rows(&ids, lens, atlas_api::Theme::Night, None)
                .unwrap()
        };
        let size = rows(LensId::Size);
        assert_eq!(size[0].value.to_bits(), size[1].value.to_bits());
        let structure = rows(LensId::Structure);
        assert_eq!(structure[0].name, structure[1].name);
        assert!(structure[0].value < structure[1].value);
        let deps = rows(LensId::Dependencies);
        assert_eq!((deps[0].id, deps[1].id), (15, 11));
        assert!(deps[0].value < deps[1].value);
        assert_eq!(deps[0].name, "#E69F00");
        assert_eq!(deps[1].name, "#12405A");
    }

    /// Once measured, a file's overview lists the graph lenses' values and
    /// names its class under Cycles and Unused (#444): colour is never the
    /// only signal.
    #[test]
    fn a_measured_file_names_its_classes() {
        let g = graph_with(&[
            (NodeId(11), MetricKey::Reach, 3.0),
            (NodeId(11), MetricKey::CycleSize, 2.0),
            (NodeId(11), MetricKey::Unused, 1.0),
        ]);
        let o = super::super::file_overview(&g, g.ix(NodeId(11)).unwrap());
        let get = |l: LensId| o.lens_values.iter().find(|v| v.lens == l).cloned().unwrap();
        assert_eq!(get(LensId::Structure).value, 3.0);
        assert_eq!(get(LensId::Cycles).class.as_deref(), Some("In a cycle"));
        assert_eq!(
            get(LensId::Unused).class.as_deref(),
            Some("Possibly unused")
        );
        assert_eq!(get(LensId::Unused).value, 40.0);
        assert_eq!(get(LensId::Dependencies).class, None);
        // Not measured: Size only.
        let g = graph();
        let o = super::super::file_overview(&g, g.ix(NodeId(11)).unwrap());
        assert_eq!(o.lens_values.len(), 1);
    }

    #[test]
    fn structure_lens_ranks_by_path_with_zero_values() {
        let g = graph();
        let (rows, _) = ranked_files(&g, Some(NodeId(3)), LensId::Structure).unwrap();
        let got: Vec<_> = rows.iter().map(|r| (r.path.as_str(), r.value)).collect();
        assert_eq!(
            got,
            [
                ("app/src/a.rs", 0.0),
                ("app/src/b.py", 0.0),
                ("app/src/deep/c.rs", 0.0),
                ("app/src/z.rs", 0.0),
            ]
        );
    }
}
