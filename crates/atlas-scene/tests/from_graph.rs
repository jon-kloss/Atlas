//! The scene input from a fixture graph written through the store's API.

use atlas_core::{
    FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind, SymbolKind,
};
use atlas_graph::{Graph, Load, NodeRow, Store};
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::model::{FileIn as LayoutFile, Measure};
use atlas_layout::{Layout, PlotRec, plan_tree_named, survey};
use atlas_scene::from_graph::{
    LensExtras, lens_values, lens_values_with, load_symbols, names, scene_input, unload_symbols,
};
use atlas_scene::{BuildingFlags, CustomValues, FloorTable, LensColour, LensId, Shape};

fn p(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

struct Fixture {
    graph: Graph,
    store: Store,
    layout: Layout,
    units: [NodeId; 2],
    files: Vec<(NodeId, &'static str, FileKind, NodeFlags, u32)>,
    plan_names: Vec<(NodeId, String)>,
}

fn row(id: NodeId, parent: Option<NodeId>, kind: NodeKind, path: &str) -> NodeRow {
    NodeRow {
        id,
        parent,
        kind,
        subkind: Subkind(0),
        name: path.rsplit('/').next().unwrap().to_owned(),
        path: p(path),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

fn fixture() -> Fixture {
    let units = [
        NodeId::derive(&p("a"), "a", NodeKind::Unit),
        NodeId::derive(&p("b"), "b", NodeKind::Unit),
    ];
    let spec: [(&str, FileKind, NodeFlags, u32); 12] = [
        ("a/src/lib.rs", FileKind::Source, NodeFlags::EMPTY, 120),
        (
            "a/src/big.rs",
            FileKind::Source,
            NodeFlags::VERY_LARGE,
            60_000,
        ),
        (
            "a/src/bad.rs",
            FileKind::Source,
            NodeFlags::PARSE_ERRORS,
            10,
        ),
        ("a/tests/t.rs", FileKind::Test, NodeFlags::EMPTY, 40),
        ("a/schema.sql", FileKind::Data, NodeFlags::EMPTY, 15),
        ("a/Cargo.toml", FileKind::Config, NodeFlags::EMPTY, 9),
        ("a/logo.png", FileKind::Asset, NodeFlags::EMPTY, 0),
        ("b/README.md", FileKind::Doc, NodeFlags::EMPTY, 30),
        (
            "b/gen/api.rs",
            FileKind::Generated,
            NodeFlags::GENERATED,
            900,
        ),
        ("b/vendor/x.js", FileKind::Source, NodeFlags::VENDORED, 700),
        ("b/app.zig", FileKind::Source, NodeFlags::STRUCTURE_ONLY, 55),
        ("b/min.js", FileKind::Source, NodeFlags::MINIFIED, 3),
    ];
    let mut store = Store::in_memory().unwrap();
    let mut files = Vec::new();
    let mut lay_files = Vec::new();
    store
        .write(|w| {
            w.upsert_nodes(&[
                row(units[0], None, NodeKind::Unit, "a"),
                row(units[1], None, NodeKind::Unit, "b"),
            ])?;
            let mut rows = Vec::new();
            let mut metrics = Vec::new();
            for &(path, kind, flags, lines) in &spec {
                let id = NodeId::derive(&p(path), path, NodeKind::File);
                let unit = if path.starts_with("a/") {
                    units[0]
                } else {
                    units[1]
                };
                let mut r = row(id, Some(unit), NodeKind::File, path);
                r.subkind = Subkind::from(kind);
                r.flags = flags;
                rows.push(r);
                if lines > 0 {
                    metrics.push((id, MetricKey::Loc, f64::from(lines)));
                    metrics.push((id, MetricKey::TotalLines, f64::from(lines) + 5.0));
                }
                files.push((id, path, kind, flags, lines));
                lay_files.push(LayoutFile {
                    id,
                    measure: if lines == 0 {
                        Measure::AssetBytes(4096)
                    } else {
                        Measure::Lines(lines)
                    },
                    first_commit: 1_000,
                    path: path.as_bytes().to_vec(),
                });
            }
            w.upsert_nodes(&rows)?;
            w.set_metrics(&metrics)
        })
        .unwrap();
    let unit_refs: Vec<UnitRef> = units
        .iter()
        .zip(["a", "b"])
        .map(|(&id, r)| UnitRef {
            id,
            root: r.as_bytes().to_vec(),
            role: None,
            name: r.to_owned(),
        })
        .collect();
    let plan = plan_tree_named(&lay_files, &unit_refs, &Grouping::default(), "repo");
    let layout = survey(&plan.tree);
    let graph = Graph::load(&store, Load::Structure).unwrap();
    Fixture {
        graph,
        store,
        layout,
        units,
        files,
        plan_names: plan.names,
    }
}

#[test]
fn every_file_appears_once_with_shape_and_flags() {
    let f = fixture();
    let out = scene_input(&f.graph, &f.layout);
    assert_eq!(out.files_without_plot, 0);
    assert_eq!(out.plots_without_file, 0);
    let files = &out.source.files;
    assert_eq!(files.len(), f.files.len());
    let mut seen = std::collections::BTreeSet::new();
    for fi in files.iter() {
        assert!(seen.insert(fi.node), "{:?} twice", fi.node);
        let &(_, path, kind, nf, lines) = f.files.iter().find(|x| x.0 == fi.node).unwrap();
        let ghost = nf.contains(NodeFlags::GENERATED)
            || nf.contains(NodeFlags::VENDORED)
            || nf.contains(NodeFlags::MINIFIED);
        let want = if ghost { Shape::Ghost } else { Shape::of(kind) };
        assert_eq!(fi.shape, want, "{path}");
        let mut flags = BuildingFlags::EMPTY;
        if nf.contains(NodeFlags::PARSE_ERRORS) {
            flags |= BuildingFlags::PARSE_PROBLEM;
        }
        if nf.contains(NodeFlags::STRUCTURE_ONLY) {
            flags |= BuildingFlags::STRUCTURE_ONLY;
        }
        if lines > 50_000 {
            flags |= BuildingFlags::VERY_LARGE;
        }
        assert_eq!(fi.flags, flags, "{path}");
        assert!(fi.unit < out.source.unit_count);
    }
    // The input is accepted by the scene's own constructor.
    let input = out.input();
    assert_eq!(input.files.len(), input.city.buildings.len());
    // Files of unit a and b land in different districts.
    let ua = files.iter().find(|x| x.node == f.files[0].0).unwrap().unit;
    let ub = files.iter().find(|x| x.node == f.files[8].0).unwrap().unit;
    assert_ne!(ua, ub);
}

#[test]
fn very_large_comes_from_the_line_count_too() {
    let mut f = fixture();
    // Drop the flag, keep the 60,000 lines.
    let id = f.files[1].0;
    let mut r = f.store.node(id).unwrap().unwrap();
    r.flags = NodeFlags::EMPTY;
    f.store.write(|w| w.upsert_nodes(&[r])).unwrap();
    let g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &f.layout);
    let fi = out.source.files.iter().find(|x| x.node == id).unwrap();
    assert!(fi.flags.contains(BuildingFlags::VERY_LARGE));
}

#[test]
fn missing_plot_and_orphan_plot_are_counted() {
    let mut f = fixture();
    // A file the layout does not know.
    let extra = NodeId::derive(&p("a/new.rs"), "a/new.rs", NodeKind::File);
    let mut r = row(extra, Some(f.units[0]), NodeKind::File, "a/new.rs");
    r.subkind = Subkind::from(FileKind::Source);
    f.store.write(|w| w.upsert_nodes(&[r])).unwrap();
    // A plot whose file is not in the graph.
    let ghost = NodeId(0xdead_beef);
    let mut plots = f.layout.plots.clone();
    let mut orphan: PlotRec = plots[0];
    orphan.node = ghost;
    plots.push(orphan);
    let layout = Layout::new(f.layout.extent, f.layout.containers.clone(), plots);
    let g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &layout);
    assert_eq!(out.files_without_plot, 1);
    assert_eq!(out.plots_without_file, 1);
    assert_eq!(out.source.files.len(), f.files.len());
    assert!(
        out.source
            .files
            .iter()
            .all(|x| x.node != ghost && x.node != extra)
    );
    assert_eq!(out.graph_ix.len(), out.source.files.len());
}

/// The graph lenses read the measure stage's metrics through the lens
/// table (#444): Structure height is reach, Dependencies fan-in over a
/// two-hue fan-out, Cycles and Unused classes; files with no metric read 0.
#[test]
fn graph_lenses_read_the_measures() {
    let mut f = fixture();
    let ids: Vec<NodeId> = f.files.iter().map(|x| x.0).collect();
    let (a, b, c) = (ids[0], ids[2], ids[3]);
    f.store
        .write(|w| {
            w.set_metrics(&[
                (a, MetricKey::Reach, 7.0),
                (a, MetricKey::FanIn, 3.0),
                (a, MetricKey::FanOut, 2.0),
                (a, MetricKey::CycleSize, 2.0),
                (b, MetricKey::CycleSize, 2.0),
                (b, MetricKey::Unused, 2.0),
                (c, MetricKey::Unused, 1.0),
            ])
        })
        .unwrap();
    let g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &f.layout);
    let at = |id: NodeId| out.source.files.iter().position(|x| x.node == id).unwrap();
    let st = lens_values(&g, &out, LensId::Structure);
    assert_eq!(st.height[at(a)], 7.0);
    assert_eq!(st.height[at(b)], 0.0);
    let dep = lens_values(&g, &out, LensId::Dependencies);
    assert_eq!(dep.height[at(a)], 3.0);
    let LensColour::TwoHue(fan_out) = &dep.colour else {
        panic!("{:?}", dep.colour)
    };
    assert_eq!((fan_out[at(a)], fan_out[at(b)]), (2.0, 0.0));
    let cyc = lens_values(&g, &out, LensId::Cycles);
    let LensColour::Classes(member, classes) = &cyc.colour else {
        panic!("{:?}", cyc.colour)
    };
    assert_eq!(classes.len(), 2);
    assert_eq!((member[at(a)], member[at(b)], member[at(c)]), (1, 1, 0));
    assert_eq!(cyc.height[at(b)], 2.0);
    let unused = lens_values(&g, &out, LensId::Unused);
    let LensColour::Classes(class, _) = &unused.colour else {
        panic!("{:?}", unused.colour)
    };
    assert_eq!((class[at(a)], class[at(b)], class[at(c)]), (0, 2, 1));
    // Lines that could be removed: the file's lines when it is marked.
    let lines = |id: NodeId| f.files.iter().find(|x| x.0 == id).unwrap().4 as f32;
    assert_eq!(unused.height[at(a)], 0.0);
    assert_eq!(unused.height[at(b)], lines(b));
    assert_eq!(unused.height[at(c)], lines(c));
    for l in LensId::ALL {
        let v = lens_values(&g, &out, l);
        assert_eq!(v.height.len(), out.source.files.len(), "{l:?}");
        atlas_scene::legend(l, &out.input(), &v.values(), atlas_scene::ThemeRamps::NIGHT).unwrap();
    }
}

/// The Custom lens reads the user's file by path: named files take its
/// values, the others read 0, and no file at all is flat.
#[test]
fn custom_lens_matches_files_by_path() {
    let f = fixture();
    let out = scene_input(&f.graph, &f.layout);
    let flat = lens_values_with(&f.graph, &out, LensId::Custom, LensExtras::default());
    assert!(flat.height.iter().all(|&h| h == 0.0));
    let mut c = CustomValues::default();
    assert!(c.insert("a/src/lib.rs", 5.0, Some(40.0)));
    assert!(c.insert("a/src/big.rs", 2.0, None));
    assert!(c.insert("not/in/the/repo.rs", 9.0, None));
    let v = lens_values_with(
        &f.graph,
        &out,
        LensId::Custom,
        LensExtras {
            git: None,
            custom: Some(&c),
        },
    );
    let LensColour::Sequential(colour) = &v.colour else {
        panic!("{:?}", v.colour)
    };
    let at = |path: &str| {
        let id = f.files.iter().find(|x| x.1 == path).expect(path).0;
        let ix = f.graph.ix(id).expect(path);
        out.graph_ix.iter().position(|&g| g == ix).expect(path)
    };
    assert_eq!(
        (colour[at("a/src/lib.rs")], v.height[at("a/src/lib.rs")]),
        (5.0, 40.0)
    );
    assert_eq!(
        (colour[at("a/src/big.rs")], v.height[at("a/src/big.rs")]),
        (2.0, 2.0)
    );
    let named = [at("a/src/lib.rs"), at("a/src/big.rs")];
    for i in 0..v.height.len() {
        if !named.contains(&i) {
            assert_eq!((colour[i], v.height[i]), (0.0, 0.0));
        }
    }
    // The other lenses ignore the file.
    let size = lens_values_with(
        &f.graph,
        &out,
        LensId::Size,
        LensExtras {
            git: None,
            custom: Some(&c),
        },
    );
    assert_eq!(
        size.height,
        lens_values(&f.graph, &out, LensId::Size).height
    );
    atlas_scene::legend(
        LensId::Custom,
        &out.input(),
        &v.values(),
        atlas_scene::ThemeRamps::NIGHT,
    )
    .unwrap();
}

#[test]
fn parser_lenses_read_the_graph() {
    let mut f = fixture();
    let ids: Vec<NodeId> = f.files.iter().map(|x| x.0).collect();
    let (a, b) = (ids[0], ids[3]);
    f.store
        .write(|w| {
            w.set_metrics(&[
                (a, MetricKey::FileComplexity, 30.0),
                (a, MetricKey::MaxComplexity, 12.0),
                (a, MetricKey::ExportedCount, 4.0),
                (b, MetricKey::ExportedCount, 0.0),
            ])
        })
        .unwrap();
    let g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &f.layout);
    let at = |id: NodeId| out.source.files.iter().position(|x| x.node == id).unwrap();
    let cx = lens_values(&g, &out, LensId::Complexity);
    assert_eq!((cx.height[at(a)], cx.height[at(b)]), (12.0, 0.0));
    let LensColour::TwoHue(v) = &cx.colour else {
        panic!("{:?}", cx.colour)
    };
    assert_eq!((v[at(a)], v[at(b)]), (30.0, 0.0));
    let api = lens_values(&g, &out, LensId::PublicApi);
    assert_eq!((api.height[at(a)], api.height[at(b)]), (4.0, 0.0));
    let LensColour::Classes(c, _) = &api.colour else {
        panic!("{:?}", api.colour)
    };
    assert_eq!((c[at(a)], c[at(b)]), (1, 0));
    // The fixture's files are all Rust: the language class is Rust's.
    let lang = lens_values(&g, &out, LensId::Language);
    let LensColour::Classes(c, _) = &lang.colour else {
        panic!("{:?}", lang.colour)
    };
    assert_eq!(c[at(a)], 0);
}

#[test]
fn lens_values_and_names() {
    let f = fixture();
    let out = scene_input(&f.graph, &f.layout);
    let size = lens_values(&f.graph, &out, LensId::Size);
    assert_eq!(size.height.len(), out.source.files.len());
    assert!(matches!(size.colour, LensColour::Height));
    for (i, fi) in out.source.files.iter().enumerate() {
        let lines = f.files.iter().find(|x| x.0 == fi.node).unwrap().4;
        assert_eq!(size.height[i], lines as f32);
    }
    let st = lens_values(&f.graph, &out, LensId::Structure);
    assert!(st.height.iter().all(|&h| h == 0.0));
    match &st.colour {
        LensColour::Category(c) => {
            let units: Vec<u32> = out.source.files.iter().map(|x| x.unit).collect();
            assert_eq!(&c[..], &units[..]);
        }
        other => panic!("{other:?}"),
    }
    // The lens values are accepted by the lens builder's checks.
    let v = size.values();
    assert_eq!(v.height.len(), out.source.files.len());

    let n = names(&f.graph, &out, &f.plan_names);
    assert_eq!(n.files.len(), out.source.files.len());
    assert_eq!(n.districts.len(), out.source.city.districts.len());
    assert_eq!(n.modules.len(), out.source.city.modules.len());
    assert!(n.districts.iter().any(|d| d == "a") && n.districts.iter().any(|d| d == "b"));
    assert!(n.files.iter().any(|x| x == "lib.rs"));
}

#[test]
fn symbols_load_and_unload() {
    let mut f = fixture();
    let lib = f.files[0].0;
    let syms = [
        (1u64, None, "Thing", SymbolKind::Struct, 10, 40),
        (2, Some(1u64), "new", SymbolKind::Method, 12, 20),
        (3, Some(1), "run", SymbolKind::Method, 22, 38),
        (4, None, "main", SymbolKind::Function, 50, 70),
    ];
    let sid = |n: u64| NodeId::derive(&p("a/src/lib.rs"), &format!("s{n}"), NodeKind::Symbol);
    let rows: Vec<NodeRow> = syms
        .iter()
        .map(|&(n, parent, name, k, s, e)| {
            let mut r = row(
                sid(n),
                Some(parent.map_or(lib, sid)),
                NodeKind::Symbol,
                "a/src/lib.rs",
            );
            r.name = name.to_owned();
            r.subkind = Subkind::from(k);
            r.file = Some(lib);
            r.start_line = s;
            r.end_line = e;
            r
        })
        .collect();
    f.store.write(|w| w.upsert_nodes(&rows)).unwrap();
    let mut g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &f.layout);
    let b = out.building_of(g.ix(lib).unwrap()).unwrap();
    let mut floors = FloorTable::new();
    let diff = load_symbols(&mut g, &f.store, &out, f.units[0], &mut floors).unwrap();
    assert!(!diff.is_empty());
    assert_ne!(floors.strip_of(b), 0);
    // Three symbol bands at least (Thing with two members, main).
    assert!(floors.strip_of(b) & 0xFF >= 3);
    assert!(g.symbols_loaded(g.ix(lib).unwrap()));
    // Loading again changes nothing.
    let again = load_symbols(&mut g, &f.store, &out, f.units[0], &mut floors).unwrap();
    assert!(again.is_empty());
    unload_symbols(&mut g, &out, f.units[0], &mut floors);
    assert_eq!(floors.strip_of(b), 0);
    assert!(!g.symbols_loaded(g.ix(lib).unwrap()));
    // A node that is not in the graph is an error.
    assert!(load_symbols(&mut g, &f.store, &out, NodeId(7), &mut floors).is_err());
}

#[test]
fn building_twice_is_identical() {
    let f = fixture();
    let a = scene_input(&f.graph, &f.layout);
    let b = scene_input(&f.graph, &f.layout);
    assert_eq!(&a.source.files[..], &b.source.files[..]);
    assert_eq!(a.graph_ix, b.graph_ix);
    let build = |o: &atlas_scene::from_graph::OwnedSceneInput| {
        atlas_scene::SceneData::build(&o.input(), 64)
    };
    let (da, db) = (build(&a), build(&b));
    assert!(da.building_count() > 0);
    assert_eq!(da.chunks.len(), db.chunks.len());
    for c in 0..da.chunks.len() as u32 {
        for s in Shape::ALL {
            let (x, y) = (da.buildings(c, s), db.buildings(c, s));
            assert_eq!(x.len(), y.len());
            for (u, v) in x.iter().zip(y) {
                assert_eq!(u.local_xy, v.local_xy);
                assert_eq!(u.color, v.color);
                assert_eq!((u.id, u.flags, u.shape), (v.id, v.flags, v.shape));
                assert!((u.height - v.height).abs() <= f32::EPSILON * u.height.abs().max(1.0));
            }
        }
    }
}

/// #557: the Hub metric flags a hub; the ten files of highest reach (ties by
/// path) are landmarks; with no reach measured there are none.
#[test]
fn hubs_and_landmarks_become_building_flags() {
    let mut f = fixture();
    let out = scene_input(&Graph::load(&f.store, Load::Structure).unwrap(), &f.layout);
    assert!(out.source.files.iter().all(|x| {
        !x.flags.contains(BuildingFlags::HUB) && !x.flags.contains(BuildingFlags::LANDMARK)
    }));
    let ids: Vec<NodeId> = f.files.iter().map(|x| x.0).collect();
    // Eleven files with reach (all but the first has reach i), file 2 a hub.
    let mut rows: Vec<(NodeId, MetricKey, f64)> = ids
        .iter()
        .enumerate()
        .take(11)
        .map(|(i, &id)| (id, MetricKey::Reach, i as f64))
        .collect();
    rows.push((ids[2], MetricKey::Hub, 1.0));
    f.store.write(|w| w.set_metrics(&rows)).unwrap();
    let g = Graph::load(&f.store, Load::Structure).unwrap();
    let out = scene_input(&g, &f.layout);
    let has = |id: NodeId, flag: BuildingFlags| {
        out.source
            .files
            .iter()
            .find(|x| x.node == id)
            .unwrap()
            .flags
            .contains(flag)
    };
    // Reach 0 (file 0) is not a landmark; reach 1..=10 are the ten.
    assert!(!has(ids[0], BuildingFlags::LANDMARK));
    for &id in &ids[1..11] {
        assert!(has(id, BuildingFlags::LANDMARK));
    }
    assert!(!has(ids[11], BuildingFlags::LANDMARK));
    assert!(has(ids[2], BuildingFlags::HUB) && !has(ids[3], BuildingFlags::HUB));
    let hubs = atlas_scene::from_graph::hubs_of(&g, &out);
    assert_eq!(hubs.len(), 1);
    // The ribbon table holds that hub as a building, ready to leave out.
    let table = atlas_scene::ribbons::graph::table_from_graph(&g, &out, &hubs);
    assert_eq!(table.hubs().len(), 1);
}
