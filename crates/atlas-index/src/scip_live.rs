//! A SCIP index in the open session (story #457): the import of
//! [`crate::scip_import`] kept in memory, so the background link pass and
//! later re-resolves write the same `Exact` edges `atlas index --links
//! --scip` writes.
//!
//! - **Open.** When the session first reads its link inputs, the index file
//!   is read and planned over them (each document checked against the file
//!   on disk). Every file is then queued: the background pass merges each
//!   covered file's Exact edges with the resolver's
//!   ([`atlas_resolve::scip::import::merge_file_edges`]). When the queue is
//!   empty the `scip_*` meta keys record the import.
//! - **Refused.** An index that cannot be read, or that the import refuses
//!   (another repository, too few symbols mapped), leaves the resolver's
//!   edges everywhere; the reason is reported and the `scip_*` keys are
//!   cleared when the pass ends.
//! - **A save.** A file an update writes or removes loses its Exact edges:
//!   its document describes the file as it was (open question Q28). Other
//!   files keep theirs, also when they are re-resolved as referrers; their
//!   Exact edges into symbols that are gone are dropped.
//! - **A full relink** (a manifest or container change, a large batch)
//!   drops every Exact edge and clears the `scip_*` keys, so the next open
//!   imports the index again.
//!
//! Nothing here runs an indexer: only the index file and the repository's
//! files are read.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use atlas_core::{NodeId, Result};
use atlas_graph::Store;
use atlas_resolve::core::FileEdges;

use crate::links::{FileRow, Held};
use crate::scip_import::ScipSummary;

/// What the session did with its SCIP index, for the status area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScipReport {
    /// The index file, as given.
    pub path: PathBuf,
    /// What the import found; `None` while the index is still to be read,
    /// and when it was refused.
    pub summary: Option<ScipSummary>,
    /// Why the index is not used: it could not be read, or it was made
    /// for another repository or another version of it.
    pub refused: Option<String>,
    /// Files whose Exact edges were replaced by the resolver's since the
    /// import, because a change on disk touched them.
    pub replaced: u64,
    /// A full relink replaced every Exact edge with the resolver's; the
    /// next open imports the index again.
    pub dropped: bool,
    /// The background pass has written the Exact edges of every covered
    /// file.
    pub done: bool,
}

/// Where the session reads the report; the link state writes it.
pub(crate) type ScipShared = Arc<Mutex<Option<ScipReport>>>;

/// The planned import, held for the life of the session.
pub(crate) struct ScipLive {
    path: PathBuf,
    /// Exact edges of each covered file whose document matched it.
    by_file: HashMap<NodeId, FileEdges>,
    report: ScipReport,
    shared: ScipShared,
    /// The `scip_*` meta keys to write when the background pass ends:
    /// `Some(Some)` records the import, `Some(None)` clears the record.
    meta_due: Option<Option<ScipSummary>>,
    /// Read and planned once, at the session's open.
    planned: bool,
}

impl ScipLive {
    pub(crate) fn new(path: PathBuf, shared: ScipShared) -> ScipLive {
        let report = ScipReport {
            path: path.clone(),
            ..ScipReport::default()
        };
        let live = ScipLive {
            path,
            by_file: HashMap::new(),
            report,
            shared,
            meta_due: None,
            planned: false,
        };
        live.publish();
        live
    }

    fn publish(&self) {
        *self.shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.report.clone());
    }

    /// Read and plan the index over the inputs just loaded, once. Returns
    /// whether every file must be re-resolved (always, the first time:
    /// covered files get their Exact edges, and after a refusal the
    /// resolver's edges replace those of an earlier import).
    pub(crate) fn plan_once(
        &mut self,
        pool: &rayon::ThreadPool,
        root: &std::path::Path,
        files: &[FileRow],
        held: &[Arc<Held>],
    ) -> bool {
        if self.planned {
            return false;
        }
        self.planned = true;
        match crate::links::plan_scip(&self.path, pool, root, files, held) {
            Ok(plan) => {
                self.by_file = files
                    .iter()
                    .zip(plan.by_file)
                    .filter_map(|(f, sf)| sf.map(|sf| (f.id, sf.edges)))
                    .collect();
                self.meta_due = Some(Some(plan.summary.clone()));
                self.report.summary = Some(plan.summary);
            }
            Err(e) => {
                self.by_file.clear();
                self.meta_due = Some(None);
                self.report.refused = Some(reason(&e));
            }
        }
        self.publish();
        true
    }

    /// The record of the import is still to be written.
    pub(crate) fn due(&self) -> bool {
        self.meta_due.is_some()
    }

    /// The Exact edges of `file`, if its document is used.
    pub(crate) fn edges(&self, file: NodeId) -> Option<&FileEdges> {
        self.by_file.get(&file)
    }

    /// An update wrote or removed `touched`, and `gone` symbols (or files)
    /// no longer exist: their files' Exact edges go, and no Exact edge of
    /// another file points into what is gone.
    pub(crate) fn touched(&mut self, touched: &[NodeId], gone: &BTreeSet<NodeId>) {
        let before = self.report.replaced;
        for id in touched {
            if self.by_file.remove(id).is_some() {
                self.report.replaced += 1;
            }
        }
        if !gone.is_empty() {
            for fe in self.by_file.values_mut() {
                fe.edges
                    .retain(|e| !gone.contains(&e.src) && !gone.contains(&e.dst));
                fe.calls
                    .retain(|c| !gone.contains(&c.edge_source()) && !gone.contains(&c.dst));
                fe.sites
                    .retain(|s| !gone.contains(&s.src) && !gone.contains(&s.dst));
            }
        }
        if self.report.replaced != before {
            self.publish();
        }
    }

    /// A full relink after the open: every file gets the resolver's edges
    /// and the record of the import goes, so the next open imports again.
    pub(crate) fn drop_all(&mut self, store: &Store) -> Result<()> {
        if !self.planned
            || self.report.refused.is_some()
            || (self.by_file.is_empty() && self.report.dropped)
        {
            return Ok(());
        }
        self.by_file.clear();
        self.meta_due = None;
        self.report.dropped = true;
        self.publish();
        crate::links::delete_scip_meta(store)
    }

    /// The background pass has nothing left: record the import (or clear
    /// the record of an earlier one).
    pub(crate) fn pass_done(&mut self, store: &mut Store) -> Result<()> {
        let Some(meta) = self.meta_due.take() else {
            return Ok(());
        };
        crate::links::set_scip_meta(store, meta.as_ref())?;
        if meta.is_some() {
            self.report.done = true;
            self.publish();
        }
        Ok(())
    }

    /// Approximate heap bytes of the Exact edges held.
    pub(crate) fn bytes(&self) -> u64 {
        self.by_file
            .values()
            .map(|fe| {
                (fe.edges.capacity() * std::mem::size_of::<atlas_resolve::core::EdgeOut>()
                    + fe.calls.capacity() * std::mem::size_of::<atlas_core::edge::CallRow>()
                    + fe.sites.capacity() * std::mem::size_of::<atlas_resolve::core::SiteOut>()
                    + 64) as u64
            })
            .sum()
    }
}

/// The refusal as the user reads it, without the error kind's prefix.
fn reason(e: &atlas_core::AtlasError) -> String {
    match e {
        atlas_core::AtlasError::Invalid(s) => s.clone(),
        other => other.to_string(),
    }
}
