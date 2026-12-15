//! The focus (#536): the neighbour set, containers, the Possible toggle,
//! the 150 cap, a symbol's own connections, and the time from a selection
//! to the ribbons and the highlight at 100,000 files.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use atlas_core::{Confidence, EdgeKind, MetricKey, NodeId, NodeKind};
use atlas_graph::{EdgeDelta, FileEdge, Graph};
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::model::{FileIn, Measure};
use atlas_scene::from_graph::{OwnedSceneInput, scene_input};
use atlas_scene::ribbons::{ContainerLevel, MAX_RIBBONS};

use super::*;

fn lay_out(graph: Graph) -> (Arc<Graph>, Arc<OwnedSceneInput>) {
    let mut units = Vec::new();
    let mut fs = Vec::new();
    for ix in graph.nodes() {
        match graph.kind(ix) {
            NodeKind::Unit => units.push(UnitRef {
                id: graph.id(ix),
                root: graph.path(ix).to_vec(),
                role: None,
                name: graph.name(ix).to_owned(),
            }),
            NodeKind::File => fs.push(FileIn {
                id: graph.id(ix),
                measure: Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(100.0) as u32),
                first_commit: 0,
                path: graph.path(ix).to_vec(),
            }),
            _ => {}
        }
    }
    let plan = atlas_layout::plan_tree_named(&fs, &units, &Grouping::default(), "repository");
    let layout = atlas_layout::survey(&plan.tree);
    let input = scene_input(&graph, &layout);
    (Arc::new(graph), Arc::new(input))
}

fn city(files: u32) -> (Arc<Graph>, Arc<OwnedSceneInput>) {
    lay_out(atlas_graph::synth::synth_graph(files, 3))
}

fn ask(node: NodeId) -> FocusAsk {
    FocusAsk {
        node,
        include_possible: false,
    }
}

/// The files at the far end of `file`'s edges in `graph`, by hand.
fn neighbours(graph: &Graph, file: NodeId, possible: bool) -> (BTreeSet<NodeId>, BTreeSet<NodeId>) {
    let ix = graph.ix(file).unwrap();
    let mut out = BTreeSet::new();
    let mut inc = BTreeSet::new();
    for (set, csr) in [(&mut out, &graph.out), (&mut inc, &graph.inc)] {
        for i in csr.row(ix) {
            let t = csr.target[i];
            if t == ix || graph.kind(t) != NodeKind::File {
                continue;
            }
            if !possible && csr.confidence[i] == Confidence::Possible {
                continue;
            }
            set.insert(graph.id(t));
        }
    }
    (out, inc)
}

/// A file of `input` with edges out and in.
fn busy_file(graph: &Graph, input: &OwnedSceneInput) -> NodeId {
    input
        .graph_ix
        .iter()
        .copied()
        .max_by_key(|&ix| {
            (
                graph.out.row(ix).len().min(20) + graph.inc.row(ix).len().min(20),
                std::cmp::Reverse(ix),
            )
        })
        .map(|ix| graph.id(ix))
        .unwrap()
}

#[test]
fn a_file_lights_itself_and_every_file_it_uses_or_that_uses_it() {
    let (graph, input) = city(3_000);
    let file = busy_file(&graph, &input);
    let (out, inc) = neighbours(&graph, file, false);
    assert!(!out.is_empty() && !inc.is_empty());
    let f = build(&graph, &input, ask(file)).expect("a focus");
    let mut want: BTreeSet<NodeId> = out.union(&inc).copied().collect();
    want.insert(file);
    assert_eq!(f.files, want.into_iter().collect::<Vec<_>>());
    assert_eq!(f.lit.uses as usize, out.len());
    assert_eq!(f.lit.used_by as usize, inc.len());
    assert_eq!(f.lit.node, file.into());
    assert!(!f.lit.symbol);
    assert_eq!(f.lit.ribbons as usize, f.ribbons.len());
    assert_eq!(f.label, graph.name(graph.ix(file).unwrap()));
    // Every ribbon has the file's building at one end.
    let b = input.building_of(graph.ix(file).unwrap()).unwrap();
    let me = ContainerRef::new(ContainerLevel::Building, b);
    assert!(f.ribbons.iter().all(|r| r.from == me || r.to == me));
    // The same ask, the same focus.
    assert_eq!(Some(f), build(&graph, &input, ask(file)));
}

#[test]
fn possible_connections_come_with_the_toggle() {
    let (graph, input) = city(3_000);
    let file = busy_file(&graph, &input);
    let ix = graph.ix(file).unwrap();
    // Make one of its edges Possible, to a file it has no other edge to.
    let row: Vec<FileEdge> = graph
        .out
        .row(ix)
        .map(|i| FileEdge {
            dst: graph.id(graph.out.target[i]),
            kind: graph.out.kind[i],
            confidence: graph.out.confidence[i],
            count: graph.out.count[i],
        })
        .collect();
    let taken: BTreeSet<NodeId> = row.iter().map(|e| e.dst).collect();
    let far = input
        .graph_ix
        .iter()
        .map(|&i| graph.id(i))
        .find(|id| {
            *id != file && !taken.contains(id) && !neighbours(&graph, file, true).1.contains(id)
        })
        .unwrap();
    let mut row2 = row.clone();
    row2.push(FileEdge {
        dst: far,
        kind: EdgeKind::Calls,
        confidence: Confidence::Possible,
        count: 3,
    });
    let mut g = (*graph).clone();
    g.apply_edges(&EdgeDelta {
        files: vec![(file, row2)],
    })
    .unwrap();
    let off = build(&g, &input, ask(file)).unwrap();
    assert!(!off.files.contains(&far));
    let on = build(
        &g,
        &input,
        FocusAsk {
            node: file,
            include_possible: true,
        },
    )
    .unwrap();
    assert!(on.files.contains(&far));
    // The synthetic graph has Possible edges of its own: at least one more.
    assert!(on.lit.uses > off.lit.uses);
    assert_eq!(
        off.stats.left_out_possible, 0,
        "left out before the ribbons"
    );
}

#[test]
fn a_module_lights_its_files_and_only_edges_that_leave_it_count() {
    let (graph, input) = city(3_000);
    let c = &input.source.city;
    let m = (0..c.modules.len())
        .find(|&m| c.modules[m].child_count >= 3)
        .unwrap();
    let id = c.module_nodes[m];
    let f = build(&graph, &input, ask(id)).expect("a module focus");
    let own: BTreeSet<NodeId> = (0..c.buildings.len())
        .filter(|&b| c.buildings[b].module == m as u32)
        .map(|b| graph.id(input.graph_ix[b]))
        .collect();
    assert!(own.iter().all(|x| f.files.contains(x)));
    let me = ContainerRef::new(ContainerLevel::Module, m as u32);
    for r in f.ribbons.iter() {
        assert!(r.from == me || r.to == me, "{r:?}");
    }
    // A district holds its modules' files.
    let d = c.modules[m].parent;
    let fd = build(&graph, &input, ask(c.district_nodes[d as usize])).unwrap();
    assert!(own.iter().all(|x| fd.files.contains(x)));
}

#[test]
fn a_node_with_no_place_on_the_map_has_no_focus() {
    let (graph, input) = city(500);
    assert!(build(&graph, &input, ask(NodeId(0xdead_beef))).is_none());
}

#[test]
fn ribbons_stay_within_the_cap_and_group_past_it() {
    // A file every other file uses: far more than 150 neighbours.
    let (graph, input) = city(3_000);
    let hub = graph.id(input.graph_ix[0]);
    let mut g = (*graph).clone();
    let files: Vec<(NodeId, Vec<FileEdge>)> = input
        .graph_ix
        .iter()
        .skip(1)
        .map(|&ix| {
            let mut row: Vec<FileEdge> = graph
                .out
                .row(ix)
                .map(|i| FileEdge {
                    dst: graph.id(graph.out.target[i]),
                    kind: graph.out.kind[i],
                    confidence: graph.out.confidence[i],
                    count: graph.out.count[i],
                })
                .filter(|e| e.dst != hub)
                .collect();
            row.push(FileEdge {
                dst: hub,
                kind: EdgeKind::Imports,
                confidence: Confidence::Resolved,
                count: 1,
            });
            (graph.id(ix), row)
        })
        .collect();
    g.apply_edges(&EdgeDelta { files }).unwrap();
    let f = build(&g, &input, ask(hub)).unwrap();
    assert!(f.lit.used_by as usize >= input.graph_ix.len() - 1);
    assert!(f.ribbons.len() <= MAX_RIBBONS, "{}", f.ribbons.len());
    assert!(f.lit.grouped);
    assert!(f.stats.grouped > 0);
    // Every neighbour is lit, drawn or not.
    assert!(f.files.len() >= input.graph_ix.len());
}

#[test]
fn a_symbol_has_its_own_connections_from_the_index() {
    use std::sync::atomic::AtomicBool;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/fixture-repo")
        .canonicalize()
        .unwrap();
    let mut store = atlas_graph::Store::in_memory().unwrap();
    let opts = atlas_index::IndexOptions {
        threads: 2,
        refs: true,
        ..atlas_index::IndexOptions::new(&root)
    };
    atlas_index::index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
    atlas_index::index_links(
        &atlas_index::LinkOptions::new(),
        &mut store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let (graph, input) = lay_out(Graph::load(&store, atlas_graph::Load::Everything).unwrap());
    // A symbol with a stored edge to a symbol of another file.
    let (sym, other) = input
        .graph_ix
        .iter()
        .flat_map(|&f| graph.symbols_of(f).into_iter().flatten())
        .find_map(|ix| {
            let id = graph.id(ix);
            let file = graph.file(ix)?;
            store.edges_from(id).ok()?.into_iter().find_map(|e| {
                let o = graph.ix(e.dst)?;
                let of = if graph.kind(o) == NodeKind::Symbol {
                    graph.file(o)?
                } else {
                    o
                };
                (of != file && input.building_of(of).is_some()).then_some((id, graph.id(of)))
            })
        })
        .expect("a symbol that uses another file");
    assert!(is_symbol(&graph, sym));
    let f = build_symbol(&graph, &input, &store, ask(sym))
        .unwrap()
        .unwrap();
    assert!(f.lit.symbol);
    assert!(f.files.contains(&other));
    assert!(f.lit.uses >= 1);
    // At file grain the file stands in, and lights at least as much.
    let file_grain = build(&graph, &input, ask(sym)).unwrap();
    assert!(!file_grain.lit.symbol);
    assert!(f.files.iter().all(|x| file_grain.files.contains(x)));
    // Not a symbol: nothing at symbol grain.
    let file = graph.id(input.graph_ix[0]);
    assert_eq!(
        build_symbol(&graph, &input, &store, ask(file)).unwrap(),
        None
    );
}

/// SDD 19, "Selection to lit connections: under 16 ms": the focus built
/// from the graph and its highlight taken by the scene worker (mask, lit
/// lens set and encoded diffs), at 100,000 synthetic files.
#[test]
#[ignore = "timing: run in release"]
fn selection_to_lit_at_100k_files() {
    use atlas_scene::{HighlightSet, SceneMsg, SceneStage, SceneWorker, WorkerConfig};
    let t = Instant::now();
    let (graph, input) = city(100_000);
    let setup_s = t.elapsed().as_secs_f64();
    let mut w = SceneWorker::new(WorkerConfig::default());
    let lens_bytes = std::cell::Cell::new(0usize);
    let mut sink = |b: atlas_scene::diff::DiffBatch| {
        for d in &b.diffs {
            if let atlas_scene::diff::SceneDiff::LensSet { bytes, .. } = d {
                lens_bytes.set(lens_bytes.get() + bytes.len());
            }
        }
    };
    // As the driver builds it: the Structure lens, measured.
    let lens = atlas_scene::from_graph::lens_values(&graph, &input, atlas_scene::LensId::Structure);
    w.handle_with(
        SceneMsg::Build {
            input_version: 1,
            source: input.source.clone(),
            lens: Some(lens),
            upto: SceneStage::Measured,
        },
        0,
        &mut sink,
    );
    assert_eq!(input.graph_ix.len(), 100_000);
    // Files by number of connections: the median and the busiest.
    let mut by_degree: Vec<(usize, Ix)> = input
        .graph_ix
        .iter()
        .map(|&ix| (graph.out.row(ix).len() + graph.inc.row(ix).len(), ix))
        .collect();
    by_degree.sort_unstable();
    let picks = [
        ("median file", by_degree[by_degree.len() / 2].1),
        ("busiest file", by_degree[by_degree.len() - 1].1),
    ];
    let mut now = 10_000u64;
    for (what, ix) in picks {
        let mut build_ms = Vec::new();
        let mut worker_ms = Vec::new();
        let mut total_ms = Vec::new();
        let mut last = None;
        for _ in 0..9 {
            // Clear first, so each run lights from nothing.
            w.handle_with(SceneMsg::Highlight(None), now, &mut sink);
            now += 10_000;
            lens_bytes.set(0);
            let t = Instant::now();
            let f = build(&graph, &input, ask(graph.id(ix))).unwrap();
            let b = t.elapsed().as_secs_f64() * 1e3;
            let t2 = Instant::now();
            w.handle_with(
                SceneMsg::Highlight(Some(HighlightSet::nodes(f.files.clone()))),
                now,
                &mut sink,
            );
            let k = t2.elapsed().as_secs_f64() * 1e3;
            assert!(lens_bytes.get() > 0, "the worker sent no lit lens set");
            now += 10_000;
            build_ms.push(b);
            worker_ms.push(k);
            total_ms.push(b + k);
            last = Some(f);
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let f = last.unwrap();
        println!(
            "focus at 100,000 files, {what}: lit {} files, {} ribbons (grouped {}); \
             focus build median {:.2} ms, worker highlight median {:.2} ms, \
             selection to lit median {:.2} ms, max {:.2} ms (setup {setup_s:.1} s)",
            f.files.len(),
            f.ribbons.len(),
            f.lit.grouped,
            med(&mut build_ms),
            med(&mut worker_ms),
            med(&mut total_ms.clone()),
            total_ms.iter().copied().fold(0.0, f64::max),
        );
    }
}

#[test]
fn changes_with_pairs_are_not_connections() {
    let (graph, input) = city(500);
    let a = graph.id(input.graph_ix[0]);
    let b = graph.id(input.graph_ix[input.graph_ix.len() - 1]);
    let mut g = (*graph).clone();
    g.apply_edges(&EdgeDelta {
        files: vec![(
            a,
            vec![FileEdge {
                dst: b,
                kind: EdgeKind::ChangesWith,
                confidence: Confidence::Likely,
                count: 9,
            }],
        )],
    })
    .unwrap();
    let f = build(&g, &input, ask(a)).unwrap();
    assert_eq!(f.lit.uses, 0);
    assert!(!f.files.contains(&b) || neighbours(&g, a, false).1.contains(&b));
}
