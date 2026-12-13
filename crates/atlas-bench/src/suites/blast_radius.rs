//! `blast-radius`: time "what depends on this, to depth N" over the
//! in-memory graph (SDD 6.5, budget in SDD 19: depth 3 on 100,000 files in
//! under 100 ms; M2 gate, SDD 23.1).
//!
//! The graph is a seeded synthetic one (`atlas_graph::synth`) unless
//! `--store` names a store written by the indexer. Queries start from two
//! groups of files: the ones with the most dependants and a seeded random
//! sample; both are reported. The gate row is the p99 of the first group at
//! depth 3 on 100,000 synthetic files; the exit code is 0 whatever the
//! timing (decision 0011). Reports hold counts and times only, never paths.

use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use atlas_core::NodeKind;
use atlas_graph::query::blast::blast_radius;
use atlas_graph::query::{EdgeFilter, Scratch};
use atlas_graph::synth::{SynthParams, synth_with};
use atlas_graph::{Graph, Ix, Load, Store};
use serde_json::json;

use crate::{Budget, Comparison, Context, Measurement, Report, Stats, Suite};

pub struct BlastRadius;

/// The budget: SDD 19, depth 3 on 100,000 files.
pub const BUDGET_MS: f64 = 100.0;
pub const GATE_FILES: u32 = 100_000;
pub const GATE_DEPTH: u32 = 3;
/// The most synthetic files a run builds (a mistyped count must not swap).
pub const MAX_FILES: u32 = 10_000_000;
pub const DEFAULT_QUERIES: usize = 1_000;
pub const DEFAULT_SEED: u64 = 1;
/// Queries run before timing starts.
const WARMUP: usize = 20;

/// Timings and sizes of one group of starts.
#[derive(Debug, Clone)]
pub struct Group {
    pub name: &'static str,
    pub ms: Vec<f64>,
    pub sizes: Vec<usize>,
    pub districts: Vec<usize>,
}

/// The `n` files with the most incoming edges that pass `filter` (ties by
/// index): the files with the most direct dependants for this query.
pub fn busiest_files(g: &Graph, n: usize, filter: &EdgeFilter) -> Vec<Ix> {
    let mut v: Vec<(usize, Ix)> = g
        .nodes()
        .filter(|&i| g.kind(i) == NodeKind::File)
        .map(|i| {
            (
                g.inc
                    .row(i)
                    .filter(|&e| filter.accepts(g.inc.kind[e], g.inc.confidence[e]))
                    .count(),
                i,
            )
        })
        .collect();
    v.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    v.into_iter().take(n).map(|(_, i)| i).collect()
}

/// `n` distinct files chosen by a seeded shuffle.
pub fn random_files(g: &Graph, n: usize, seed: u64) -> Vec<Ix> {
    let mut files: Vec<Ix> = g.nodes().filter(|&i| g.kind(i) == NodeKind::File).collect();
    let mut state = seed ^ 0x5eed_b1a5_7000_0001;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let take = n.min(files.len());
    for i in 0..take {
        let j = i + (next() % (files.len() - i) as u64) as usize;
        files.swap(i, j);
    }
    files.truncate(take);
    files
}

/// Run every start once (after a warm-up) and record time and result size.
pub fn time_group(
    name: &'static str,
    g: &Graph,
    starts: &[Ix],
    depth: u32,
    filter: &EdgeFilter,
) -> Group {
    let mut scratch = Scratch::new();
    for &s in starts
        .iter()
        .cycle()
        .take(WARMUP.min(starts.len().max(1) * 4))
    {
        std::hint::black_box(blast_radius(g, &[s], depth, filter, &mut scratch));
    }
    let mut out = Group {
        name,
        ms: Vec::with_capacity(starts.len()),
        sizes: Vec::with_capacity(starts.len()),
        districts: Vec::with_capacity(starts.len()),
    };
    for &s in starts {
        let t = Instant::now();
        let r = blast_radius(g, &[s], depth, filter, &mut scratch);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        out.ms.push(ms);
        out.sizes.push(r.nodes.len());
        out.districts.push(r.per_district.len());
        std::hint::black_box(&r);
    }
    out
}

impl Suite for BlastRadius {
    fn name(&self) -> &'static str {
        "blast-radius"
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let o = &ctx.options;
        let depth = o.depth.unwrap_or(GATE_DEPTH);
        let queries = o.queries.unwrap_or(DEFAULT_QUERIES);
        if queries == 0 {
            bail!("--queries must be at least 1");
        }
        let seed = o.seed.unwrap_or(DEFAULT_SEED);
        let t = Instant::now();
        let (graph, source, requested_files) = match &o.store {
            Some(path) => {
                let store = Store::open_read_only(path)
                    .map_err(|e| anyhow::anyhow!("cannot open the store: {e}"))?;
                let g = Graph::load(&store, Load::Structure)
                    .map_err(|e| anyhow::anyhow!("cannot load the graph: {e}"))?;
                (g, "store", None)
            }
            None => {
                let files = o.files.unwrap_or(GATE_FILES);
                if !(1..=MAX_FILES).contains(&files) {
                    bail!("--files must be 1 to {MAX_FILES}, got {files}");
                }
                (
                    synth_with(&SynthParams::new(files, seed)),
                    "synthetic",
                    Some(files),
                )
            }
        };
        let build_ms = t.elapsed().as_secs_f64() * 1e3;
        let files = graph
            .nodes()
            .filter(|&i| graph.kind(i) == NodeKind::File)
            .count();
        let filter = EdgeFilter::dependencies();
        let high = time_group(
            "high_in_degree",
            &graph,
            &busiest_files(&graph, queries, &filter),
            depth,
            &filter,
        );
        let random = time_group(
            "random",
            &graph,
            &random_files(&graph, queries, seed),
            depth,
            &filter,
        );

        let mut r = ctx.new_report(self.name());
        r.params = json!({
            "source": source,
            "files": files,
            "seed": (source == "synthetic").then_some(seed),
            "depth": depth,
            "queries": queries,
            "edges": graph.out.len(),
            "graph_ms": build_ms,
            "filter": "dependency kinds, Likely or better",
            "generator": requested_files.map(|_| json!({
                "files_per_module": 25, "modules_per_unit": 32, "avg_out_degree": 6,
                "module_share_pct": 60, "unit_share_pct": 25, "possible_pct": 8,
                "note": "assumed ratios, see atlas_graph::synth",
            })),
        });
        let gate = source == "synthetic" && files as u32 == GATE_FILES && depth == GATE_DEPTH;
        for g in [&high, &random] {
            if g.ms.is_empty() {
                r.notes
                    .push(format!("group {} is empty: the graph has no files", g.name));
                continue;
            }
            let mut ms = g.ms.clone();
            let stats = Stats::from_samples(&mut ms).context("no samples")?;
            let m = |id: &str, unit: &str, v: f64, b: Option<Budget>, s: Option<Stats>| {
                let mut m = Measurement::new(&format!("{}.{id}", g.name), unit, v, b, None);
                m.stats = s;
                m
            };
            let p99_budget = (gate && g.name == "high_in_degree").then(|| Budget {
                limit: BUDGET_MS,
                comparison: Comparison::Le,
                source: "SDD 19: blast radius, depth 3, 100,000 files".into(),
            });
            let size_mean = g.sizes.iter().sum::<usize>() as f64 / g.sizes.len() as f64;
            let dist_mean = g.districts.iter().sum::<usize>() as f64 / g.districts.len() as f64;
            r.measurements
                .push(m("p50_ms", "ms", stats.p50, None, Some(stats.clone())));
            r.measurements
                .push(m("p95_ms", "ms", stats.p95, None, None));
            r.measurements
                .push(m("p99_ms", "ms", stats.p99, p99_budget, None));
            r.measurements
                .push(m("max_ms", "ms", stats.max, None, None));
            r.measurements
                .push(m("result_nodes_mean", "nodes", size_mean, None, None));
            r.measurements.push(m(
                "result_nodes_max",
                "nodes",
                g.sizes.iter().copied().max().unwrap_or(0) as f64,
                None,
                None,
            ));
            r.measurements
                .push(m("districts_mean", "districts", dist_mean, None, None));
        }
        r.measurements.push(Measurement::new(
            "graph.edges",
            "edges",
            graph.out.len() as f64,
            None,
            None,
        ));
        r.measurements.push(Measurement::new(
            "graph.files",
            "files",
            files as f64,
            None,
            None,
        ));
        if !gate {
            r.notes.push(format!(
                "not the gate row: the gate is the synthetic graph at {GATE_FILES} files, depth {GATE_DEPTH}"
            ));
        }
        r.notes.push(
            "the gate number must come from the M1 Mac (decision 0001); this run is for the machine named in the host block"
                .into(),
        );
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_graph::synth::synth_graph;

    #[test]
    fn groups_are_deterministic_and_sized() {
        let g = synth_graph(2000, 1);
        let f = EdgeFilter::dependencies();
        let a = busiest_files(&g, 50, &f);
        assert_eq!(a, busiest_files(&g, 50, &f));
        let in_deg = |i: Ix| {
            g.inc
                .row(i)
                .filter(|&e| f.accepts(g.inc.kind[e], g.inc.confidence[e]))
                .count()
        };
        assert!(a.windows(2).all(|w| in_deg(w[0]) >= in_deg(w[1])));
        let r = random_files(&g, 50, 3);
        assert_eq!(r, random_files(&g, 50, 3));
        assert_ne!(r, random_files(&g, 50, 4));
        let mut d = r.clone();
        d.sort_unstable();
        d.dedup();
        assert_eq!(d.len(), 50);
        assert_eq!(random_files(&g, 10_000, 1).len(), 2000);
    }
}
