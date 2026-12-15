//! Builds the scene of an index and prints counts and build times.
//!
//! `cargo run --release -p atlas-scene --example scene_stats -- --store <index.sqlite>`
//! `cargo run --release -p atlas-scene --example scene_stats -- --synthetic 100000`
//! `cargo run --release -p atlas-scene --example scene_stats -- --synth-graph 100000`
//!
//! `--synth-graph` uses `atlas_graph::synth`, which has file-to-file edges;
//! `--synthetic` has none. With `--store`, the edges of a store written
//! with `atlas index --links` are loaded. Ribbons are then counted per zoom
//! level that shows highways (Systems: districts, Modules: modules), with
//! hub edges kept and left out (SDD 6.3). The landmarks (the ten files of
//! highest reach, SDD 10) and the hubs are listed, so a tester can check a
//! real repository's.
//!
//! The layout is planned and surveyed here from the graph (units from Unit
//! nodes, files with their line counts); the app will use its lock file.

use std::path::PathBuf;
use std::time::Instant;

use atlas_core::{FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::{Graph, Load, NodeRow, Store};
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::model::{FileIn, Measure};
use atlas_layout::{plan_tree_named, survey};
use atlas_scene::from_graph::{OwnedSceneInput, hubs_of, lens_values, names, scene_input};
use atlas_scene::ribbons::{Grain, ViewParams, crosses_sibling_plate, graph::table_from_graph};
use atlas_scene::{BuildingFlags, LensId, SceneData, Shape, ZoomLevel};

fn synthetic(n: usize) -> Store {
    let mut store = Store::in_memory().expect("store");
    let kinds = [
        (FileKind::Source, "rs", 70),
        (FileKind::Test, "rs", 12),
        (FileKind::Config, "toml", 6),
        (FileKind::Doc, "md", 5),
        (FileKind::Asset, "png", 4),
        (FileKind::Data, "sql", 2),
        (FileKind::Generated, "rs", 1),
    ];
    let mut rows = Vec::with_capacity(n);
    let mut metrics = Vec::with_capacity(n * 2);
    let mut state = 1u64;
    for i in 0..n {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let r = (state >> 33) as u32;
        let mut pick = r % 100;
        let mut chosen = kinds[0];
        for k in kinds {
            if pick < k.2 {
                chosen = k;
                break;
            }
            pick -= k.2;
        }
        let path = format!("d{}/m{}/f{i}.{}", i % 40, (i / 40) % 25, chosen.1);
        let p = RepoPath::try_from(path.as_str()).expect("path");
        let id = NodeId::derive(&p, &path, NodeKind::File);
        rows.push(NodeRow {
            id,
            parent: None,
            kind: NodeKind::File,
            subkind: Subkind::from(chosen.0),
            name: format!("f{i}.{}", chosen.1),
            path: p,
            file: None,
            start_line: 0,
            end_line: 0,
            lang: Lang::Rust,
            flags: if chosen.0 == FileKind::Generated {
                NodeFlags::GENERATED
            } else {
                NodeFlags::EMPTY
            },
            content_hash: None,
        });
        if chosen.0 == FileKind::Asset {
            metrics.push((id, MetricKey::Bytes, f64::from(r % 100_000 + 1)));
        } else {
            metrics.push((id, MetricKey::Loc, f64::from(r % 900 + 1)));
        }
        metrics.push((id, MetricKey::FirstCommitTime, 1_000.0 + i as f64));
    }
    store
        .write(|w| {
            w.upsert_nodes(&rows)?;
            w.set_metrics(&metrics)
        })
        .expect("write");
    store
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut store_path = None;
    let mut synth = None;
    let mut synth_graph = None;
    const USAGE: &str =
        "usage: scene_stats (--store <index.sqlite> | --synthetic <files> | --synth-graph <files>)";
    while let Some(a) = args.next() {
        match a.as_str() {
            "--store" => store_path = args.next().map(PathBuf::from),
            "--synthetic" => synth = Some(number(args.next(), USAGE)),
            "--synth-graph" => synth_graph = Some(number(args.next(), USAGE)),
            _ => {
                eprintln!("{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let sources = usize::from(store_path.is_some())
        + usize::from(synth.is_some())
        + usize::from(synth_graph.is_some());
    if sources != 1 {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let t = Instant::now();
    let store = match (&store_path, synth, synth_graph) {
        (Some(p), _, _) => match Store::open_read_only(p) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("cannot open store {}: {e}", p.display());
                std::process::exit(1);
            }
        },
        (None, Some(n), _) => Some(synthetic(n)),
        (None, None, Some(_)) => None,
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    let graph = match (&store, synth_graph) {
        (Some(store), _) => {
            let mut g = Graph::load(store, Load::Structure).expect("load graph");
            if let Err(e) = g.load_edges(store) {
                println!("edges: not available: {e}");
            }
            g
        }
        (None, Some(n)) => atlas_graph::synth::synth_graph(n, 1),
        (None, None) => unreachable!("checked above"),
    };
    println!("graph load      {:>9.1} ms", ms(t));

    let t = Instant::now();
    let mut units = Vec::new();
    let mut files = Vec::new();
    for ix in graph.nodes() {
        match graph.kind(ix) {
            NodeKind::Unit => units.push(UnitRef {
                id: graph.id(ix),
                root: graph.path(ix).to_vec(),
                role: None,
                name: graph.name(ix).to_owned(),
            }),
            NodeKind::File => {
                let asset = graph.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset);
                let measure = if asset {
                    Measure::AssetBytes(graph.metric(MetricKey::Bytes, ix).unwrap_or(1.0) as u64)
                } else {
                    Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(0.0) as u32)
                };
                files.push(FileIn {
                    id: graph.id(ix),
                    measure,
                    first_commit: graph.metric(MetricKey::FirstCommitTime, ix).unwrap_or(0.0)
                        as i64,
                    path: graph.path(ix).to_vec(),
                });
            }
            _ => {}
        }
    }
    let plan = plan_tree_named(&files, &units, &Grouping::default(), "repository");
    let layout = survey(&plan.tree);
    println!("layout survey   {:>9.1} ms", ms(t));

    let t = Instant::now();
    let out = scene_input(&graph, &layout);
    let t_input = ms(t);
    let t = Instant::now();
    let size = lens_values(&graph, &out, LensId::Size);
    let structure = lens_values(&graph, &out, LensId::Structure);
    let t_lens = ms(t);
    let t = Instant::now();
    let table = names(&graph, &out, &plan.names);
    let t_names = ms(t);
    println!("scene input     {t_input:>9.1} ms");
    println!("lens values     {t_lens:>9.1} ms (size and structure)");
    println!("names           {t_names:>9.1} ms");

    let t = Instant::now();
    let input = out.input();
    let data = SceneData::build(&input, 64);
    println!("scene data      {:>9.1} ms", ms(t));

    println!(
        "files: {} placed, {} without a plot, {} plots without a file",
        out.source.files.len(),
        out.files_without_plot,
        out.plots_without_file
    );
    for s in Shape::ALL {
        let n: usize = (0..data.chunks.len() as u32)
            .map(|c| data.buildings(c, s).len())
            .sum();
        println!("  {s:?}: {n}");
    }
    let (m, d, r) = data.block_counts();
    println!(
        "levels: {} buildings, {m} module blocks, {d} district blocks, {r} region blocks",
        data.building_count()
    );
    let city = &out.source.city;
    println!(
        "city: {} regions, {} districts, {} modules; names: {} districts, {} modules, {} files",
        city.regions.len(),
        city.districts.len(),
        city.modules.len(),
        table.districts.len(),
        table.modules.len(),
        table.files.len()
    );
    marks(&graph, &out, &data);
    ribbons(&graph, &out);
    let max = |v: &[f32]| v.iter().copied().fold(0.0f32, f32::max);
    println!(
        "size lens: max {} lines; structure reach max {}",
        max(&size.height),
        max(&structure.height)
    );
}

/// Hubs listed in full up to this many; above it, the count and the first
/// ones.
const HUBS_LISTED: usize = 20;

/// The landmarks (by reach, ties by path, as the scene marks them) and the
/// hubs, and how many of each have a spot for their label.
fn marks(graph: &Graph, out: &OwnedSceneInput, data: &SceneData) {
    let flagged = |flag: BuildingFlags| -> Vec<usize> {
        out.source
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.flags.contains(flag))
            .map(|(i, _)| i)
            .collect()
    };
    let spots = |flag: BuildingFlags| data.spots.iter().filter(|s| s.flags & flag.0 != 0).count();
    let path = |i: usize| String::from_utf8_lossy(graph.path(out.graph_ix[i])).into_owned();
    let reach = |i: usize| graph.metric(MetricKey::Reach, out.graph_ix[i]);
    let mut landmarks = flagged(BuildingFlags::LANDMARK);
    landmarks.sort_by(|&a, &b| {
        let r = |i| reach(i).unwrap_or(0.0);
        r(b).total_cmp(&r(a)).then_with(|| path(a).cmp(&path(b)))
    });
    println!(
        "landmarks: {} ({} with a label spot){}",
        landmarks.len(),
        spots(BuildingFlags::LANDMARK),
        if landmarks.is_empty() {
            "; none until reach is measured (`atlas index --links`)"
        } else {
            ""
        }
    );
    for (n, &i) in landmarks.iter().enumerate() {
        let r = reach(i).map_or_else(|| "-".to_owned(), |r| format!("{r}"));
        println!("  {:>2}. reach {r:>8}  {}", n + 1, path(i));
    }
    let mut hubs = flagged(BuildingFlags::HUB);
    hubs.sort_by_key(|&i| path(i));
    println!(
        "hubs: {} ({} with a label spot)",
        hubs.len(),
        spots(BuildingFlags::HUB)
    );
    for &i in hubs.iter().take(HUBS_LISTED) {
        println!("  {}", path(i));
    }
    if hubs.len() > HUBS_LISTED {
        println!("  and {} more", hubs.len() - HUBS_LISTED);
    }
}

/// Ribbons per zoom level that shows highways, Possible edges off and on,
/// with hub edges kept and left out.
fn ribbons(graph: &Graph, out: &OwnedSceneInput) {
    let hubs = hubs_of(graph, out);
    let t = Instant::now();
    let table = table_from_graph(graph, out, &hubs);
    let s = table.stats();
    println!(
        "ribbon table    {:>9.1} ms, {} rows; edge count between modules {}, inside modules {}, unplaced {}",
        ms(t),
        table.rows(),
        s.between,
        s.inside,
        s.unplaced
    );
    let city = &out.source.city;
    for level in ZoomLevel::ALL {
        let Some(grain) = Grain::for_level(level) else {
            continue;
        };
        for include_possible in [false, true] {
            for leave_out_hubs in [false, true] {
                let t = Instant::now();
                let set = table.view(
                    city,
                    &ViewParams {
                        grain,
                        include_possible,
                        leave_out_hubs,
                        ..ViewParams::default()
                    },
                );
                let t_view = ms(t);
                let st = set.stats;
                println!(
                    "  ribbons {level:?} ({grain:?} grain, possible {}, hubs {}): {} of {} pairs, {} merged up; dropped {} pairs (ends met {}, count {}; no parent {}, count {}); hub edges left out {}; {:.1} ms",
                    if include_possible { "on" } else { "off" },
                    if leave_out_hubs { "left out" } else { "kept" },
                    set.ribbons.len(),
                    st.pairs,
                    st.merged_pairs,
                    st.dropped_pairs,
                    st.dropped_met_pairs,
                    st.dropped_met,
                    st.dropped_top_pairs,
                    st.dropped_top,
                    st.left_out_hubs,
                    t_view
                );
                if leave_out_hubs {
                    continue;
                }
                let cross = set
                    .ribbons
                    .iter()
                    .filter(|r| crosses_sibling_plate(city, r))
                    .count();
                println!(
                    "    {cross} of {} ribbons have a straight 2D segment over a sibling plate ({:.0}%)",
                    set.ribbons.len(),
                    cross as f64 * 100.0 / set.ribbons.len().max(1) as f64
                );
            }
        }
    }
}

/// A number argument, or the usage message and exit 2.
fn number<T: std::str::FromStr>(v: Option<String>, usage: &str) -> T {
    match v.and_then(|v| v.parse().ok()) {
        Some(n) => n,
        None => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
