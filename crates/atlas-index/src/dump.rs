//! A canonical text form of the stored graph, for golden tests and for
//! comparing two runs (SDD 23.3 golden index snapshots).
//!
//! The dump holds no times of day, no absolute paths and nothing about the
//! machine: the `root` and `atlas_version` meta values are left out. Nodes
//! are sorted by path bytes, then start and end line, then kind, then id;
//! each node's metrics follow it in key order. Edges are sorted by
//! (src, dst, kind), then edge sites by (file, line, src, dst, kind), ids
//! compared as unsigned hex as printed.

use std::collections::BTreeMap;
use std::io::Write;

use atlas_core::{AtlasError, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Result};
use atlas_graph::Store;
use atlas_graph::schema::meta_key;

use crate::cold::hex;

/// The first line of every dump; bump the number when the format changes.
pub const DUMP_HEADER: &str = "atlas-graph-dump 2";

fn io(e: std::io::Error) -> AtlasError {
    AtlasError::from(e)
}

fn quoted(bytes: &[u8]) -> String {
    format!("\"{}\"", bytes.escape_ascii())
}

fn flag_names(flags: NodeFlags) -> String {
    let mut names: Vec<String> = Vec::new();
    let mut rest = flags.bits();
    for (f, name) in NodeFlags::NAMED {
        if flags.contains(f) {
            names.push(name.to_string());
            rest &= !f.bits();
        }
    }
    if rest != 0 {
        names.push(format!("0x{rest:x}"));
    }
    if names.is_empty() {
        "-".into()
    } else {
        names.join("|")
    }
}

fn id_text(id: Option<NodeId>) -> String {
    id.map_or_else(|| "-".into(), |id| format!("{:016x}", id.as_i64() as u64))
}

/// Write the canonical dump of `store` to `out`.
pub fn dump_graph(store: &Store, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "{DUMP_HEADER}").map_err(io)?;
    let conn = store.raw_connection();
    let mut meta: Vec<(String, String)> = conn
        .prepare("SELECT key, value FROM meta")
        .and_then(|mut st| {
            st.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })?
            .collect()
        })
        .map_err(|e| AtlasError::Store(e.to_string()))?;
    meta.sort();
    for (k, v) in meta {
        // `text_index` says whether a derived table is filled (story #315).
        if k == meta_key::ROOT
            || k == crate::adapters::FINGERPRINT
            || k == meta_key::ATLAS_VERSION
            || k == meta_key::TEXT_INDEX
            || k == meta_key::ORPHANS
            || k == crate::measure::LINKS_VERSION
            || k == crate::measure::MEASURED_FOR
            || k == crate::measure::MEASURE_RULES_KEY
            || (k == crate::measure::LANDMARKS && v.is_empty())
        {
            continue;
        }
        writeln!(out, "meta {k} {}", quoted(v.as_bytes())).map_err(io)?;
    }

    let mut metrics: BTreeMap<NodeId, Vec<(MetricKey, f64)>> = BTreeMap::new();
    for key in MetricKey::ALL {
        for (n, v) in store.metrics(key)? {
            metrics.entry(n).or_default().push((key, v));
        }
    }
    let mut nodes = Vec::new();
    store.for_each_node(&[], |n| nodes.push(n))?;
    nodes.sort_by(|a, b| {
        (a.path.as_bytes(), a.start_line, a.end_line, a.kind, a.id).cmp(&(
            b.path.as_bytes(),
            b.start_line,
            b.end_line,
            b.kind,
            b.id,
        ))
    });
    for n in &nodes {
        let sub = match n.kind {
            NodeKind::File => n
                .subkind
                .file_kind(n.kind)
                .map_or_else(|| n.subkind.0.to_string(), |k| format!("{k:?}")),
            NodeKind::Symbol => n
                .subkind
                .symbol_kind(n.kind)
                .map_or_else(|| n.subkind.0.to_string(), |k| format!("{k:?}")),
            _ => n.subkind.0.to_string(),
        };
        writeln!(
            out,
            "node {} {:?}/{} path={} name={} parent={} file={} lines={}-{} lang={:?} flags={} hash={}",
            id_text(Some(n.id)),
            n.kind,
            sub,
            quoted(n.path.as_bytes()),
            quoted(n.name.as_bytes()),
            id_text(n.parent),
            id_text(n.file),
            n.start_line,
            n.end_line,
            n.lang,
            flag_names(n.flags),
            n.content_hash.map_or_else(|| "-".into(), |h| hex(&h)),
        )
        .map_err(io)?;
        if let Some(ms) = metrics.remove(&n.id) {
            let text: Vec<String> = ms.iter().map(|(k, v)| format!("{k:?}={v}")).collect();
            writeln!(out, "  metrics {}", text.join(" ")).map_err(io)?;
        }
    }
    // Metrics of nodes that do not exist would be a bug; show them. Their
    // node numbers map to no id (story #385), so only the count is shown.
    let orphans: i64 = conn
        .query_row(
            "SELECT count(*) FROM metric WHERE node NOT IN (SELECT id FROM node)",
            [],
            |r| r.get(0),
        )
        .map_err(|e| AtlasError::Store(e.to_string()))?;
    if orphans > 0 {
        writeln!(out, "orphan-metrics {orphans}").map_err(io)?;
    }

    let mut aliases: Vec<(RepoPath, NodeId)> = Vec::new();
    {
        let mut st = conn
            .prepare("SELECT a.old_path, n.hash FROM alias a JOIN node n ON n.id = a.node")
            .map_err(|e| AtlasError::Store(e.to_string()))?;
        let mut rows = st.query([]).map_err(|e| AtlasError::Store(e.to_string()))?;
        while let Some(r) = rows.next().map_err(|e| AtlasError::Store(e.to_string()))? {
            let bytes = r
                .get_ref(0)
                .map_err(|e| AtlasError::Store(e.to_string()))?
                .as_bytes()
                .map_err(|e| AtlasError::Store(e.to_string()))?
                .to_vec();
            let node: i64 = r.get(1).map_err(|e| AtlasError::Store(e.to_string()))?;
            aliases.push((RepoPath::from_bytes(bytes)?, NodeId::from_i64(node)));
        }
    }
    aliases.sort();
    for (p, n) in aliases {
        writeln!(
            out,
            "alias {} -> {}",
            quoted(p.as_bytes()),
            id_text(Some(n))
        )
        .map_err(io)?;
    }

    let mut edges = Vec::new();
    store.for_each_edge(|e| edges.push(e))?;
    edges.sort_by_key(|e| (e.src, e.dst, e.kind));
    for e in edges {
        writeln!(
            out,
            "edge {} {} {:?} {:?} {}",
            id_text(Some(e.src)),
            id_text(Some(e.dst)),
            e.kind,
            e.confidence,
            e.count
        )
        .map_err(io)?;
    }

    let mut sites = Vec::new();
    store.for_each_site(|s| sites.push(s))?;
    sites.sort_by_key(|s| (s.file, s.line, s.src, s.dst, s.kind));
    for s in sites {
        writeln!(
            out,
            "site {} {} {} {:?} {}",
            id_text(Some(s.file)),
            s.line,
            id_text(Some(s.src)),
            s.kind,
            id_text(Some(s.dst)),
        )
        .map_err(io)?;
    }

    // Counts only: author names and emails and per-author lines are personal
    // data and are never dumped (story #314, open question Q18). Changes-with
    // edges and the history metrics above carry none.
    let count = |sql: &str| -> Result<i64> {
        conn.query_row(sql, [], |r| r.get(0))
            .map_err(|e| AtlasError::Store(e.to_string()))
    };
    let history = count("SELECT count(*) FROM history")?;
    if history > 0 {
        writeln!(out, "history rows {history}").map_err(io)?;
        writeln!(out, "authors {}", count("SELECT count(*) FROM author")?).map_err(io)?;
        writeln!(out, "blame rows {}", count("SELECT count(*) FROM blame")?).map_err(io)?;
    }
    Ok(())
}

/// [`dump_graph`] into a string.
pub fn dump_string(store: &Store) -> Result<String> {
    let mut buf = Vec::new();
    dump_graph(store, &mut buf)?;
    String::from_utf8(buf).map_err(|e| AtlasError::Invalid(e.to_string()))
}
