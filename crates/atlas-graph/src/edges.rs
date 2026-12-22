//! Edges, edge sites and the name index (SDD 18.2, 18.4): writes owned by a
//! file, lookups by end point, and the size of each table.
//!
//! Ownership: an edge the resolver writes is owned by the file its sites are
//! in. Every such edge has at least one site, and all its sites are in that
//! one file: no two files write the same (src, dst, kind). The resolver
//! keeps this by taking `src` from the file itself (the file node or one of
//! its symbols). [`WriteTx::replace_file_edges`] checks what it can see (each
//! site is in the file, each edge has a site, no edge is given twice); it
//! cannot see another file's sites for the same key without a scan, so a key
//! shared across files is a caller bug that loses the other file's edge. Edges with no sites
//! (`ChangesWith`) are owned by their kind and replaced with
//! [`WriteTx::delete_edges_of_kind`] and [`WriteTx::upsert_edges`].

use atlas_core::{AtlasError, Confidence, EdgeKind, NodeId, NodeKind, Result};
use rusqlite::params;

use crate::db_err;
use crate::store::Store;
use crate::write::{EdgeRow, WriteTx};

/// One row of `edge_site`: a place in `file` where the edge
/// (`src`, `dst`, `kind`) is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SiteRow {
    pub src: NodeId,
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub file: NodeId,
    /// 1-based line.
    pub line: u32,
}

impl WriteTx<'_> {
    /// Replace resolver edges and sites owned by `file`. File-to-resource
    /// and resource-to-file sites are an independent projection.
    ///
    /// Every site must be in `file`, every edge must have at least one site
    /// and appear once; otherwise nothing is written and an error is returned. A site
    /// whose edge is not in `edges` is refused too. Repeated sites (same
    /// file, line and edge) are stored once.
    pub fn replace_file_edges(
        &mut self,
        file: NodeId,
        edges: &[EdgeRow],
        sites: &[SiteRow],
    ) -> Result<()> {
        self.replace_sites(file, edges, sites, false)
    }

    /// Replace only the resource sites in this file. The file is the
    /// destination of Receives, the source of all other effects. Never
    /// invalidate ordered calls or the resolver's revision for this file.
    pub fn replace_resource_edges(
        &mut self,
        file: NodeId,
        edges: &[EdgeRow],
        sites: &[SiteRow],
    ) -> Result<()> {
        for edge in edges {
            let resource = match edge.kind {
                EdgeKind::Receives if edge.dst == file => edge.src,
                EdgeKind::Reads | EdgeKind::Writes | EdgeKind::Sends | EdgeKind::ConfiguredBy
                    if edge.src == file =>
                {
                    edge.dst
                }
                _ => {
                    return Err(AtlasError::Invalid(
                        "invalid resource edge direction".into(),
                    ));
                }
            };
            let id = self.num(resource, "resource")?;
            let kind: u8 = self
                .tx
                .prepare_cached("SELECT kind FROM node WHERE id = ?1")
                .and_then(|mut st| st.query_row([id], |row| row.get(0)))
                .map_err(db_err)?;
            if kind != NodeKind::Resource.value() {
                return Err(AtlasError::Invalid("expected a resource endpoint".into()));
            }
        }
        self.replace_sites(file, edges, sites, true)
    }

    fn replace_sites(
        &mut self,
        file: NodeId,
        edges: &[EdgeRow],
        sites: &[SiteRow],
        resources: bool,
    ) -> Result<()> {
        check_owned(file, edges, sites)?;
        let f = match self.num_opt(file)? {
            Some(f) => f,
            // A file not stored owns no rows, and may be given none.
            None if edges.is_empty() => return Ok(()),
            None => return Err(crate::write::not_stored("file", file)),
        };
        // Check the opposite endpoint, not just the kind: Express
        // registrations also use Receives. A dangling resolver endpoint
        // must still be cleared when its old symbol no longer exists.
        for sql in [
            "DELETE FROM edge WHERE (src, dst, kind) IN \
                (SELECT src, dst, kind FROM edge_site s WHERE file = ?1 AND \
                 EXISTS (SELECT 1 FROM node WHERE id = CASE WHEN s.src = ?1 THEN s.dst ELSE s.src END \
                         AND kind = ?2) = ?3)",
            "DELETE FROM edge_site AS s WHERE file = ?1 AND \
                 EXISTS (SELECT 1 FROM node WHERE id = CASE WHEN s.src = ?1 THEN s.dst ELSE s.src END \
                         AND kind = ?2) = ?3",
        ] {
            self.tx
                .prepare_cached(sql)
                .and_then(|mut s| s.execute(params![f, NodeKind::Resource.value(), resources]))
                .map_err(db_err)?;
        }
        if !resources {
            for sql in [
                "DELETE FROM call_site WHERE file = ?1",
                "DELETE FROM call_revision WHERE file = ?1",
            ] {
                self.tx
                    .prepare_cached(sql)
                    .and_then(|mut s| s.execute([f]))
                    .map_err(db_err)?;
            }
        }
        self.upsert_edges(edges)?;
        let tx = self.tx;
        let mut st = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO edge_site (src, dst, kind, file, line) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for s in sites {
            let (src, dst) = (
                self.num(s.src, "site source")?,
                self.num(s.dst, "site target")?,
            );
            st.execute(params![src, dst, s.kind.value(), f, s.line])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete every edge of `kind` with its sites. For edges with no sites,
    /// such as `ChangesWith`, which are rewritten as a whole. Scans `edge`
    /// and `edge_site` (no index on kind).
    pub fn delete_edges_of_kind(&mut self, kind: EdgeKind) -> Result<()> {
        if kind == EdgeKind::Calls {
            self.tx
                .execute_batch("DELETE FROM call_site; DELETE FROM call_revision")
                .map_err(db_err)?;
        }
        for sql in [
            "DELETE FROM edge WHERE kind = ?1",
            "DELETE FROM edge_site WHERE kind = ?1",
        ] {
            self.tx
                .prepare_cached(sql)
                .and_then(|mut s| s.execute([kind.value()]))
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete the edges with these keys (src, dst, kind), with their sites.
    /// For edges with no sites that a stage keeps up to date one by one,
    /// such as `Tests`, without the scans of
    /// [`WriteTx::delete_edges_of_kind`]. A key not stored, or naming a node
    /// not stored, is skipped. Each key is one primary-key delete in `edge`
    /// and one range of `edge_site`. The file owns the sites even when
    /// a resource is the source and the consumer file the destination.
    pub fn delete_edges(&mut self, keys: &[(NodeId, NodeId, EdgeKind)]) -> Result<()> {
        for &(src, dst, kind) in keys {
            let (Some(s), Some(d)) = (self.num_opt(src)?, self.num_opt(dst)?) else {
                continue;
            };
            if kind == EdgeKind::Calls {
                self.tx
                    .prepare_cached("DELETE FROM call_site WHERE dst = ?1 AND coalesce(projected_src, src) = ?2")
                    .and_then(|mut st| st.execute(params![d, s]))
                    .map_err(db_err)?;
            }
            self.tx
                .prepare_cached("DELETE FROM edge WHERE src = ?1 AND dst = ?2 AND kind = ?3")
                .and_then(|mut st| st.execute(params![s, d, kind.value()]))
                .map_err(db_err)?;
            self.tx
                .prepare_cached(
                    "DELETE FROM edge_site WHERE file = \
                     (SELECT CASE WHEN kind = ?4 THEN ?2 ELSE coalesce(file, id) END \
                      FROM node WHERE id = ?1) AND src = ?1 AND dst = ?2 AND kind = ?3",
                )
                .and_then(|mut st| {
                    st.execute(params![s, d, kind.value(), NodeKind::Resource.value()])
                })
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Replace the names `file` refers to in the name index. `names` are
    /// [`atlas_core::refs::name_key`] values; repeats are stored once, and an
    /// empty list removes the file's rows.
    ///
    /// Deletes by file, which uses the `ref_name_file` index (a scan without
    /// it). When the caller knows the file's previous names, use
    /// [`WriteTx::replace_ref_names_from`]; on a store known to hold no rows
    /// for the file, use [`WriteTx::insert_ref_names`]. Neither needs the
    /// index. Whether the index stays is open (story #301, question Q4).
    pub fn replace_ref_names(&mut self, file: NodeId, names: &[u64]) -> Result<()> {
        let Some(f) = self.num_opt(file)? else {
            return self.insert_ref_names(file, names);
        };
        self.tx
            .prepare_cached("DELETE FROM ref_name WHERE file = ?1")
            .and_then(|mut s| s.execute([f]))
            .map_err(db_err)?;
        self.insert_ref_names(file, names)
    }

    /// As [`WriteTx::replace_ref_names`], deleting the rows of `old` (the
    /// file's previous names) by primary key instead of by file. Rows of the
    /// file not in `old` are left in place, so `old` must be complete.
    pub fn replace_ref_names_from(&mut self, file: NodeId, old: &[u64], new: &[u64]) -> Result<()> {
        let Some(f) = self.num_opt(file)? else {
            return self.insert_ref_names(file, new);
        };
        let mut st = self
            .tx
            .prepare_cached("DELETE FROM ref_name WHERE name = ?1 AND file = ?2")
            .map_err(db_err)?;
        for n in old {
            st.execute(params![*n as i64, f]).map_err(db_err)?;
        }
        self.insert_ref_names(file, new)
    }

    /// Add `names` for `file` with no delete: for the cold path, where the
    /// table is known to hold no rows for the file (a new store). Repeats
    /// are stored once.
    pub fn insert_ref_names(&mut self, file: NodeId, names: &[u64]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        let f = self.num(file, "file")?;
        let mut st = self
            .tx
            .prepare_cached("INSERT OR IGNORE INTO ref_name (name, file) VALUES (?1,?2)")
            .map_err(db_err)?;
        for n in names {
            st.execute(params![*n as i64, f]).map_err(db_err)?;
        }
        Ok(())
    }
}

fn check_owned(file: NodeId, edges: &[EdgeRow], sites: &[SiteRow]) -> Result<()> {
    if let Some(s) = sites.iter().find(|s| s.file != file) {
        return Err(AtlasError::Invalid(format!(
            "edge site in file {} given for file {}",
            s.file, file
        )));
    }
    let mut keys: Vec<(NodeId, NodeId, EdgeKind)> =
        sites.iter().map(|s| (s.src, s.dst, s.kind)).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut edge_keys: Vec<(NodeId, NodeId, EdgeKind)> =
        edges.iter().map(|e| (e.src, e.dst, e.kind)).collect();
    edge_keys.sort_unstable();
    if let Some(w) = edge_keys.windows(2).find(|w| w[0] == w[1]) {
        return Err(AtlasError::Invalid(format!(
            "file {file}: edge {} -> {} {:?} given twice",
            w[0].0, w[0].1, w[0].2
        )));
    }
    if keys != edge_keys {
        return Err(AtlasError::Invalid(format!(
            "file {file}: {} edges but sites for {} edges; every edge needs a site and every site an edge",
            edge_keys.len(),
            keys.len()
        )));
    }
    Ok(())
}

fn edge_from(r: &rusqlite::Row<'_>) -> Result<EdgeRow> {
    let kind: u8 = r.get(2).map_err(db_err)?;
    let conf: u8 = r.get(3).map_err(db_err)?;
    Ok(EdgeRow {
        src: NodeId::from_i64(r.get(0).map_err(db_err)?),
        dst: NodeId::from_i64(r.get(1).map_err(db_err)?),
        kind: EdgeKind::from_value(kind).ok_or_else(|| bad("edge kind", kind))?,
        confidence: Confidence::from_value(conf).ok_or_else(|| bad("confidence", conf))?,
        count: r.get(4).map_err(db_err)?,
    })
}

fn site_from(r: &rusqlite::Row<'_>) -> Result<SiteRow> {
    let kind: u8 = r.get(2).map_err(db_err)?;
    Ok(SiteRow {
        src: NodeId::from_i64(r.get(0).map_err(db_err)?),
        dst: NodeId::from_i64(r.get(1).map_err(db_err)?),
        kind: EdgeKind::from_value(kind).ok_or_else(|| bad("edge kind", kind))?,
        file: NodeId::from_i64(r.get(3).map_err(db_err)?),
        line: r.get(4).map_err(db_err)?,
    })
}

fn bad(what: &str, v: u8) -> AtlasError {
    AtlasError::Store(format!("unknown {what} {v} in the store"))
}

impl Store {
    /// Edges with ends mapped back to 64-bit ids, `?1` a 64-bit id.
    fn edges_where(&self, sql: &str, id: NodeId) -> Result<Vec<EdgeRow>> {
        let mut st = self.conn.prepare_cached(sql).map_err(db_err)?;
        let mut rows = st.query([id.as_i64()]).map_err(db_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            out.push(edge_from(r)?);
        }
        Ok(out)
    }

    /// Edges leaving `src`, in (dst, kind) order (signed ids).
    pub fn edges_from(&self, src: NodeId) -> Result<Vec<EdgeRow>> {
        self.edges_where(
            "SELECT a.hash, b.hash, e.kind, e.confidence, e.count FROM node a \
             JOIN edge e ON e.src = a.id JOIN node b ON b.id = e.dst \
             WHERE a.hash = ?1 ORDER BY b.hash, e.kind",
            src,
        )
    }

    /// Edges arriving at `dst`, in (src, kind) order (signed ids).
    pub fn edges_to(&self, dst: NodeId) -> Result<Vec<EdgeRow>> {
        self.edges_where(
            "SELECT a.hash, b.hash, e.kind, e.confidence, e.count FROM node b \
             JOIN edge e ON e.dst = b.id JOIN node a ON a.id = e.src \
             WHERE b.hash = ?1 ORDER BY a.hash, e.kind",
            dst,
        )
    }

    /// The sites of one edge, in (file, line) order. Scans `edge_site`: meant
    /// for one edge at a time (an inspector row), not for loops over edges.
    pub fn sites_of(&self, src: NodeId, dst: NodeId, kind: EdgeKind) -> Result<Vec<SiteRow>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT a.hash, b.hash, s.kind, f.hash, s.line FROM edge_site s \
                 JOIN node a ON a.id = s.src JOIN node b ON b.id = s.dst \
                 JOIN node f ON f.id = s.file \
                 WHERE s.src = (SELECT id FROM node WHERE hash = ?1) \
                 AND s.dst = (SELECT id FROM node WHERE hash = ?2) AND s.kind = ?3 \
                 ORDER BY f.hash, s.line",
            )
            .map_err(db_err)?;
        let mut rows = st
            .query(params![src.as_i64(), dst.as_i64(), kind.value()])
            .map_err(db_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            out.push(site_from(r)?);
        }
        Ok(out)
    }

    /// Call `f` for every site, in (file, line, src, dst, kind) order,
    /// signed ids. Reads every site into memory first.
    pub fn for_each_site(&self, mut f: impl FnMut(SiteRow)) -> Result<()> {
        let mut st = self
            .conn
            .prepare(
                "SELECT a.hash, b.hash, s.kind, f.hash, s.line FROM edge_site s \
                 JOIN node a ON a.id = s.src JOIN node b ON b.id = s.dst \
                 JOIN node f ON f.id = s.file",
            )
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            out.push(site_from(r)?);
        }
        out.sort_unstable_by_key(|s| {
            (
                s.file.as_i64(),
                s.line,
                s.src.as_i64(),
                s.dst.as_i64(),
                s.kind,
            )
        });
        out.into_iter().for_each(&mut f);
        Ok(())
    }

    /// The files whose references name `name` (a
    /// [`atlas_core::refs::name_key`]), in the store's id order (signed).
    pub fn files_referring(&self, name: u64) -> Result<Vec<NodeId>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT n.hash FROM ref_name r JOIN node n ON n.id = r.file \
                 WHERE r.name = ?1 ORDER BY n.hash",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map([name as i64], |r| r.get::<_, i64>(0))
            .map_err(db_err)?;
        rows.map(|r| r.map(NodeId::from_i64).map_err(db_err))
            .collect()
    }

    /// Bytes of every table and index, from SQLite's `dbstat`, by name.
    /// Includes `sqlite_schema`, automatic indexes and the shadow tables of
    /// `text_index`; the sum is the database size less free pages.
    pub fn table_bytes(&self) -> Result<Vec<(String, u64)>> {
        let mut st = self
            .conn
            .prepare("SELECT name, sum(pgsize) FROM dbstat GROUP BY name ORDER BY name")
            .map_err(db_err)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(db_err)?;
        rows.map(|r| r.map(|(n, b)| (n, b as u64)).map_err(db_err))
            .collect()
    }
}
