//! What one live run costs on the repository thread at 100,000 and
//! 1,000,000 files (#141): the graph copy (time and heap), the plan tree a
//! structural change needs, the scene input and lens values, and the rules
//! for change. Measurement, not a gate (run by hand):
//!
//! `cargo test --release -p atlas-app --test live_cost -- --ignored --nocapture`

use std::time::Instant;

use atlas_app::repo::place;
use atlas_core::{FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::{Graph, Load, NodeRow, Store};
use atlas_layout::{Change, LiveLayout, model::Measure};
use atlas_scene::from_graph::{lens_values, scene_input};

fn row(id: NodeId, parent: Option<NodeId>, kind: NodeKind, path: &str) -> NodeRow {
    NodeRow {
        id,
        parent,
        kind,
        subkind: if kind == NodeKind::File {
            Subkind::from(FileKind::Source)
        } else {
            Subkind(0)
        },
        name: path.rsplit('/').next().unwrap_or("").to_owned(),
        path: RepoPath::try_from(path).unwrap(),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

/// Units of 2,000 files in modules of 20.
fn graph(files: usize) -> Graph {
    let mut rows = Vec::with_capacity(files + files / 20 + files / 2000 + 2);
    let mut metrics = Vec::with_capacity(files * 2);
    let mut unit = None;
    let mut module = None;
    for f in 0..files {
        let (u, m) = (f / 2000, f / 20);
        if f % 2000 == 0 {
            let p = format!("u{u}");
            let id = NodeId::derive(&RepoPath::try_from(p.as_str()).unwrap(), &p, NodeKind::Unit);
            rows.push(row(id, None, NodeKind::Unit, &p));
            unit = Some(id);
        }
        if f % 20 == 0 {
            let p = format!("u{u}/m{m}");
            let id = NodeId::derive(
                &RepoPath::try_from(p.as_str()).unwrap(),
                &p,
                NodeKind::Module,
            );
            rows.push(row(id, unit, NodeKind::Module, &p));
            module = Some(id);
        }
        let p = format!("u{u}/m{m}/f{f}.rs");
        let id = NodeId::derive(&RepoPath::try_from(p.as_str()).unwrap(), &p, NodeKind::File);
        rows.push(row(id, module, NodeKind::File, &p));
        metrics.push((id, MetricKey::Loc, 20.0 + (f % 400) as f64));
        metrics.push((id, MetricKey::FirstCommitTime, 1_000.0 + f as f64));
    }
    let mut store = Store::in_memory().unwrap();
    store
        .write(|w| {
            w.upsert_nodes(&rows)?;
            w.set_metrics(&metrics)
        })
        .unwrap();
    Graph::load(&store, Load::Structure).unwrap()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

#[test]
#[ignore]
fn live_run_costs() {
    for files in [100_000usize, 1_000_000] {
        let g = graph(files);
        let heap = g.heap_bytes() as f64 / 1e6;
        let t = Instant::now();
        let copy = g.clone();
        let clone_ms = ms(t);
        let t = Instant::now();
        let tree = place::plan_tree(&g, "repo");
        let plan_ms = ms(t);
        let layout = atlas_layout::survey(&tree);
        let t = Instant::now();
        let mut live = LiveLayout::from_layout(layout.clone(), &tree).unwrap();
        let from_layout_ms = ms(t);
        let some = layout.plots[layout.plots.len() / 2].node;
        let t = Instant::now();
        live.apply(&[Change::Measure(some, Measure::Lines(3_000))])
            .unwrap();
        let apply_ms = ms(t);
        let t = Instant::now();
        let layout = live.layout();
        let layout_ms = ms(t);
        let t = Instant::now();
        let input = scene_input(&g, &layout);
        let input_ms = ms(t);
        let t = Instant::now();
        let _lens = lens_values(&g, &input, atlas_scene::LensId::Size);
        let lens_ms = ms(t);
        drop(copy);
        println!(
            "files={files} graph_heap_mb={heap:.0} clone_ms={clone_ms:.1} plan_tree_ms={plan_ms:.1} \
             live_layout_ms={from_layout_ms:.1} apply_ms={apply_ms:.2} layout_copy_ms={layout_ms:.1} \
             scene_input_ms={input_ms:.1} lens_ms={lens_ms:.1}"
        );
    }
}
