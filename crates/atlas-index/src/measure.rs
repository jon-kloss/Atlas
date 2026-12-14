//! The measure stage (SDD 18.2 stage 7, story #312): whole-graph metrics of
//! the file graph, computed from the stored edges and written to `metric`.
//!
//! [`measure`] loads the graph (structure nodes and file-grain edges, no
//! symbols), then computes with dependency edges at `Likely` or better:
//!
//! * `Reach` for every parsed file, 0 included, so "0" and "not measured"
//!   differ; `FanIn`, `FanOut`, `CycleSize` (cycles of more than one file)
//!   and `Hub` (value 1) only where non-zero;
//! * `Unused` (2 unused, 1 possibly unused) for files and symbols, by the
//!   provisional rules of [`atlas_graph::query::unused`].
//!
//! One transaction deletes the old values of those keys and writes the new
//! ones, so a failed run leaves the old metrics. `meta` then holds
//! `measured_for` (the `links_version` the metrics were computed from, so a
//! reader sees stale ones) and `landmarks` (ten file ids, 16 hex digits
//! each, comma separated, best first).
//!
//! The result does not depend on `threads`: reach blocks are added with
//! integer addition.

use std::time::Instant;

use atlas_core::{AtlasError, MetricKey, NodeFlags, NodeKind, Result};
use atlas_graph::Store;
use atlas_graph::memory::{Graph, Load};
use atlas_graph::query::EdgeFilter;
use atlas_graph::query::cycles::{cycle_size, file_cycles};
use atlas_graph::query::fan::{fan_in, fan_out, hubs};
use atlas_graph::query::reach::{ReachPlan, ReachScratch, landmarks, reach_blocks, reach_finish};
use atlas_graph::query::unused::{UnusedLevel, unused_files};
use rayon::prelude::*;

use crate::cold::WORKER_STACK;

/// `meta` key: a counter that changes with every write of links.
pub const LINKS_VERSION: &str = "links_version";
/// `meta` key: the `links_version` the stored metrics were computed from.
pub const MEASURED_FOR: &str = "measured_for";
/// `meta` key: the ten landmark file ids, comma separated.
pub const LANDMARKS: &str = "landmarks";

/// The metrics this stage owns.
pub const KEYS: [MetricKey; 6] = [
    MetricKey::Reach,
    MetricKey::FanIn,
    MetricKey::FanOut,
    MetricKey::CycleSize,
    MetricKey::Hub,
    MetricKey::Unused,
];

/// What a run did. Timings are milliseconds and never stored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasureSummary {
    pub load_ms: f64,
    pub reach_ms: f64,
    pub cycles_ms: f64,
    pub unused_ms: f64,
    pub write_ms: f64,
    /// Live files in the graph.
    pub files: u64,
    /// File cycles (strongly connected sets of more than one file).
    pub cycles: u64,
    pub hubs: u64,
    pub unused_files: u64,
    pub possibly_unused_files: u64,
    pub unused_symbols: u64,
    pub possibly_unused_symbols: u64,
    /// Threads used for reach.
    pub threads: usize,
    /// Peak resident memory of the process in kilobytes after the run (Linux
    /// only, 0 elsewhere).
    pub peak_kb: u64,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// The current `links_version`, 0 when none was written.
pub fn links_version(store: &Store) -> Result<u64> {
    Ok(store
        .meta(LINKS_VERSION)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0))
}

/// Note that links were written: the next [`measure`] records this value.
pub fn bump_links_version(store: &mut Store) -> Result<()> {
    let next = links_version(store)? + 1;
    store.write(|w| w.set_meta(LINKS_VERSION, &next.to_string()))
}

/// Remove the measured metrics and their `meta` rows: the links they
/// described are gone.
pub fn clear(store: &mut Store) -> Result<()> {
    store.write(|w| {
        w.delete_metric_keys(&KEYS)?;
        w.set_meta(MEASURED_FOR, "")?;
        w.set_meta(LANDMARKS, "")?;
        w.set_meta(LINKS_VERSION, "0")
    })
}

/// Whether the stored metrics were computed from the links as they are.
pub fn is_current(store: &Store) -> Result<bool> {
    Ok(store.meta(MEASURED_FOR)?.as_deref() == Some(links_version(store)?.to_string().as_str()))
}

/// Measure the stored graph and write the metrics. `threads` 0 means the
/// core count minus one.
pub fn measure(store: &mut Store, threads: usize) -> Result<MeasureSummary> {
    let t = Instant::now();
    let g = Graph::load(store, Load::Structure)?;
    let load_ms = ms(t);
    let mut sum = measure_graph(store, &g, threads)?;
    sum.load_ms = load_ms;
    sum.peak_kb = peak_kb();
    Ok(sum)
}

/// [`measure`] over a graph the caller already holds (it must be loaded from
/// `store` as it is now).
pub fn measure_graph(store: &mut Store, g: &Graph, threads: usize) -> Result<MeasureSummary> {
    let version = links_version(store)?;
    let (m, mut sum) = measure_rows(store, g, threads)?;
    sum.write_ms = write_measures(store, &m, version)?;
    Ok(sum)
}

/// The metric rows and landmarks of one measure run, not yet written.
pub struct Measured {
    rows: Vec<(atlas_core::NodeId, MetricKey, f64)>,
    landmarks: Vec<String>,
}

/// Compute the measures of `g` without writing (story #422): `store` is
/// only read, so a second, read-only connection serves while the writer
/// is free. Write them with [`write_measures`].
pub fn measure_rows(
    store: &Store,
    g: &Graph,
    threads: usize,
) -> Result<(Measured, MeasureSummary)> {
    let threads = atlas_parse::resolve_threads(threads).map_err(AtlasError::Invalid)?;
    let filter = EdgeFilter::dependencies();
    let mut sum = MeasureSummary {
        threads,
        ..Default::default()
    };

    let t = Instant::now();
    let plan = ReachPlan::new(g, &filter);
    let blocks: Vec<_> = plan.blocks().collect();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(WORKER_STACK)
        .build()
        .map_err(|e| AtlasError::Invalid(format!("thread pool: {e}")))?;
    let acc = pool.install(|| {
        blocks
            .par_iter()
            .fold(
                || (plan.accumulator(), ReachScratch::new()),
                |(mut acc, mut scratch), b| {
                    reach_blocks(&plan, b.clone(), &mut scratch, &mut acc);
                    (acc, scratch)
                },
            )
            .map(|(acc, _)| acc)
            .reduce_with(|mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += y;
                }
                a
            })
            .unwrap_or_else(|| plan.accumulator())
    });
    let reach = reach_finish(g, &plan, &acc);
    sum.reach_ms = ms(t);

    let t = Instant::now();
    let comps = plan.components();
    let cycles = file_cycles(g, comps);
    sum.cycles = cycles.len() as u64;
    let cyc = cycle_size(g, comps);
    let fin = fan_in(g, &filter);
    let fout = fan_out(g, &filter);
    let hub = hubs(g, &filter);
    sum.hubs = hub.len() as u64;
    let top = landmarks(g, &reach);
    sum.cycles_ms = ms(t);

    let t = Instant::now();
    let exported = store.files_with_exported_symbols()?;
    let files = unused_files(g, |f| exported.contains(&g.id(f)));
    let symbols = store.unused_symbols()?;
    sum.unused_ms = ms(t);

    let mut rows = Vec::new();
    for n in 0..g.structure_len() as u32 {
        if !g.is_live(n) || g.kind(n) != NodeKind::File {
            continue;
        }
        sum.files += 1;
        let id = g.id(n);
        let i = n as usize;
        if g.flags(n).bits() & NodeFlags::NOT_PARSED.bits() == 0 {
            rows.push((id, MetricKey::Reach, f64::from(reach[i])));
        }
        for (key, v) in [
            (MetricKey::FanIn, fin[i]),
            (MetricKey::FanOut, fout[i]),
            (MetricKey::CycleSize, cyc[i]),
        ] {
            if v > 0 {
                rows.push((id, key, f64::from(v)));
            }
        }
    }
    for &h in &hub {
        rows.push((g.id(h), MetricKey::Hub, 1.0));
    }
    for (f, level) in &files {
        rows.push((g.id(*f), MetricKey::Unused, level.value()));
        match level {
            UnusedLevel::Unused => sum.unused_files += 1,
            UnusedLevel::PossiblyUnused => sum.possibly_unused_files += 1,
        }
    }
    for (id, level) in &symbols {
        rows.push((*id, MetricKey::Unused, level.value()));
        match level {
            UnusedLevel::Unused => sum.unused_symbols += 1,
            UnusedLevel::PossiblyUnused => sum.possibly_unused_symbols += 1,
        }
    }
    let landmarks: Vec<String> = top.iter().map(|&n| format!("{:016x}", g.id(n).0)).collect();
    Ok((Measured { rows, landmarks }, sum))
}

impl Measured {
    /// Every value, by node and key.
    pub fn rows(&self) -> &[(atlas_core::NodeId, MetricKey, f64)] {
        &self.rows
    }

    /// What must change in `stored` (read with [`stored_measures`]) for it
    /// to hold these values: rows to set and (node, key) pairs to delete.
    pub fn diff(&self, stored: &StoredMeasures) -> MeasureDiff {
        let mut left = stored.0.clone();
        let mut set = Vec::new();
        for &(id, key, v) in &self.rows {
            match left.remove(&(id, key)) {
                Some(old) if old.to_bits() == v.to_bits() => {}
                _ => set.push((id, key, v)),
            }
        }
        let mut delete: Vec<(atlas_core::NodeId, MetricKey)> = left.into_keys().collect();
        delete.sort_unstable_by_key(|&(id, k)| (id, k.value()));
        MeasureDiff {
            set,
            delete,
            landmarks: self.landmarks.join(","),
        }
    }
}

/// The stored values of the measure keys.
#[derive(Clone, Debug, Default)]
pub struct StoredMeasures(std::collections::HashMap<(atlas_core::NodeId, MetricKey), f64>);

/// Read the stored values of [`KEYS`].
pub fn stored_measures(store: &Store) -> Result<StoredMeasures> {
    let mut out = std::collections::HashMap::new();
    for key in KEYS {
        for (id, v) in store.metrics(key)? {
            out.insert((id, key), v);
        }
    }
    Ok(StoredMeasures(out))
}

/// The writes that bring stored measures to a new run's values.
#[derive(Clone, Debug, Default)]
pub struct MeasureDiff {
    pub set: Vec<(atlas_core::NodeId, MetricKey, f64)>,
    pub delete: Vec<(atlas_core::NodeId, MetricKey)>,
    landmarks: String,
}

/// Write `d`, computed from the links at `version`: the store then holds
/// what [`write_measures`] of the same run would write. Returns the write
/// time, ms.
pub fn write_measure_diff(store: &mut Store, d: &MeasureDiff, version: u64) -> Result<f64> {
    let t = Instant::now();
    store.write(|w| {
        for &(id, key) in &d.delete {
            w.delete_metrics(&[id], &[key])?;
        }
        w.set_metrics(&d.set)?;
        w.set_meta(MEASURED_FOR, &version.to_string())?;
        w.set_meta(LANDMARKS, &d.landmarks)
    })?;
    Ok(ms(t))
}

/// Replace the stored measures with `m`, computed from the links at
/// `version` of [`links_version`]. Returns the write time, ms.
pub fn write_measures(store: &mut Store, m: &Measured, version: u64) -> Result<f64> {
    let t = Instant::now();
    store.write(|w| {
        w.delete_metric_keys(&KEYS)?;
        w.set_metrics(&m.rows)?;
        w.set_meta(MEASURED_FOR, &version.to_string())?;
        w.set_meta(LANDMARKS, &m.landmarks.join(","))
    })?;
    Ok(ms(t))
}

/// The ten landmark file ids the last run stored, best first.
pub fn stored_landmarks(store: &Store) -> Result<Vec<atlas_core::NodeId>> {
    let Some(v) = store.meta(LANDMARKS)? else {
        return Ok(Vec::new());
    };
    v.split(',')
        .filter(|s| !s.is_empty())
        .map(|s| {
            u64::from_str_radix(s, 16)
                .map(atlas_core::NodeId)
                .map_err(|_| AtlasError::Store(format!("bad landmark id {s:?}")))
        })
        .collect()
}

/// Peak resident memory in kilobytes (`VmHWM`), 0 where unknown.
fn peak_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}
