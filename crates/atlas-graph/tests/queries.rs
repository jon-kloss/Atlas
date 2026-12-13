//! Whole-graph queries on the synthetic graph: determinism, and timing and
//! peak extra memory at 100,000 and 1,000,000 files (ignored; run with
//! `cargo test --release -p atlas-graph --test queries -- --ignored --nocapture`).

use std::time::Instant;

use atlas_graph::Graph;
use atlas_graph::memory::csr::{Csr, EdgeIx};
use atlas_graph::query::EdgeFilter;
use atlas_graph::query::cycles::{cycle_size, file_cycles, module_cycles};
use atlas_graph::query::fan::{fan_in, fan_out, hubs};
use atlas_graph::query::reach::{
    ReachPlan, ReachScratch, landmarks, reach, reach_blocks, reach_finish,
};
use atlas_graph::query::scc::components;
use atlas_graph::synth::synth_graph;

/// A `kB` line of `/proc/self/status`, in bytes (Linux only).
fn status_bytes(key: &str) -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with(key))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// Run `f`; return its result, milliseconds, and how far the peak resident
/// memory rose above what was resident before, in MB (Linux: the peak is
/// reset through `/proc/self/clear_refs`; elsewhere `None`). A lower bound
/// on the extra memory: the allocator reuses memory freed by earlier steps.
fn measure<T>(f: impl FnOnce() -> T) -> (T, f64, Option<f64>) {
    let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    let base = status_bytes("VmRSS:");
    let t = Instant::now();
    let out = f();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let peak = status_bytes("VmHWM:");
    let mb = match (reset, base, peak) {
        (true, Some(b), Some(p)) => Some(p.saturating_sub(b) as f64 / 1e6),
        _ => None,
    };
    (out, ms, mb)
}

fn mb(v: Option<f64>) -> String {
    v.map_or("n/a".to_owned(), |v| format!("{v:.1} MB"))
}

/// The synthetic graph with only the edges whose target has a lower index
/// than their source: no cycles, many more components.
fn acyclic(mut g: Graph) -> Graph {
    let mut e = Vec::new();
    for s in 0..g.structure_len() as u32 {
        for i in g.out.row(s) {
            let d = g.out.target[i];
            if d < s {
                e.push(EdgeIx {
                    src: s,
                    dst: d,
                    kind: g.out.kind[i],
                    confidence: g.out.confidence[i],
                    count: 1,
                });
            }
        }
    }
    let n = g.structure_len();
    let ids: Vec<_> = (0..n as u32).map(|i| g.id(i)).collect();
    g.out = Csr::build(n, &e, true, |i| ids[i as usize]);
    g.inc = Csr::build(n, &e, false, |i| ids[i as usize]);
    g
}

#[test]
fn results_repeat_and_do_not_depend_on_the_split() {
    let f = EdgeFilter::dependencies();
    for g in &[synth_graph(20_000, 3), acyclic(synth_graph(20_000, 3))] {
        let r = reach(g, &f);
        assert_eq!(r, reach(g, &f));
        // Four "threads", each with its own accumulator and a share of the
        // blocks, summed in reverse.
        let plan = ReachPlan::new(g, &f);
        let blocks: Vec<_> = plan.blocks().collect();
        let mut accs: Vec<Vec<u32>> = (0..4).map(|_| plan.accumulator()).collect();
        for (i, b) in blocks.into_iter().enumerate() {
            reach_blocks(&plan, b, &mut ReachScratch::new(), &mut accs[i % 4]);
        }
        let mut total = plan.accumulator();
        for acc in accs.iter().rev() {
            for (t, a) in total.iter_mut().zip(acc) {
                *t += a;
            }
        }
        assert_eq!(reach_finish(g, &plan, &total), r);
        assert_eq!(landmarks(g, &r), landmarks(g, &reach(g, &f)));
        let c = components(g, &f);
        assert_eq!(c, components(g, &f));
        assert_eq!(file_cycles(g, &c), file_cycles(g, &components(g, &f)));
        assert_eq!(module_cycles(g, &f), module_cycles(g, &f));
        assert_eq!(hubs(g, &f), hubs(g, &f));
        assert_eq!(fan_in(g, &f), fan_in(g, &f));
    }
}

fn report(label: &str, g: &Graph) {
    let f = EdgeFilter::dependencies();
    let (c, ms, m) = measure(|| components(g, &f));
    let largest = (0..c.len() as u32).map(|i| c.size(i)).max().unwrap_or(0);
    println!(
        "{label}: components {ms:.0} ms, {} resident growth; {} components, largest {largest}, {} file edges",
        mb(m),
        c.len(),
        c.edge_count()
    );
    let (r, ms, m) = measure(|| reach(g, &f));
    let max = r.iter().max().copied().unwrap_or(0);
    let mean = r.iter().map(|&v| v as f64).sum::<f64>() / c.files().len().max(1) as f64;
    println!(
        "{label}: reach {ms:.0} ms, {} resident growth; max {max}, mean {mean:.0}",
        mb(m)
    );
    let plan = ReachPlan::new(g, &f);
    let mut scratch = ReachScratch::new();
    let mut acc = plan.accumulator();
    reach_blocks(&plan, 0..plan.component_count(), &mut scratch, &mut acc);
    println!(
        "{label}: reach working set {:.1} MB (plan {:.1}, scratch {:.1}, accumulator {:.1})",
        (plan.heap_bytes() + scratch.heap_bytes() + acc.len() * 4) as f64 / 1e6,
        plan.heap_bytes() as f64 / 1e6,
        scratch.heap_bytes() as f64 / 1e6,
        (acc.len() * 4) as f64 / 1e6
    );
    drop((plan, scratch, acc));
    let (l, ms, m) = measure(|| landmarks(g, &r));
    println!(
        "{label}: landmarks {ms:.1} ms, {} resident growth; {} landmarks",
        mb(m),
        l.len()
    );
    let (_, ms, m) = measure(|| (fan_in(g, &f), fan_out(g, &f)));
    println!(
        "{label}: fan-in and fan-out {ms:.0} ms, {} resident growth",
        mb(m)
    );
    let (h, ms, m) = measure(|| hubs(g, &f));
    println!(
        "{label}: hubs {ms:.0} ms, {} resident growth; {} hubs",
        mb(m),
        h.len()
    );
    let (fc, ms, m) = measure(|| {
        let c = components(g, &f);
        (file_cycles(g, &c), cycle_size(g, &c))
    });
    println!(
        "{label}: file cycles with components {ms:.0} ms, {} resident growth; {} cycles, largest {}",
        mb(m),
        fc.0.len(),
        fc.0.first().map_or(0, |c| c.size())
    );
    let (mc, ms, m) = measure(|| module_cycles(g, &f));
    println!(
        "{label}: module cycles {ms:.0} ms, {} resident growth; {} cycles, largest {}",
        mb(m),
        mc.len(),
        mc.first().map_or(0, |c| c.size())
    );
}

#[test]
#[ignore]
fn timing_on_the_synthetic_graph() {
    for files in [100_000, 1_000_000] {
        let g = synth_graph(files, 1);
        report(&format!("synthetic {files}"), &g);
        let g = acyclic(g);
        report(&format!("acyclic {files}"), &g);
    }
}
