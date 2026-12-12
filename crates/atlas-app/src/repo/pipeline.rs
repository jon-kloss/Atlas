//! The index pipeline as the repository session calls it. The real one is
//! `atlas_index::index_cold`, the same code path as `atlas index`; tests put
//! a fake in its place.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::Result;
use atlas_graph::Store;
use atlas_index::{IndexEvent, IndexOptions, IndexSummary, index_cold};

/// Runs one cold index of `root` into `store`. Events go to `events` on the
/// calling thread, ending with one `Finished` or `Failed`, as
/// [`index_cold`] documents; setting `cancel` stops it.
pub trait Pipeline: Send + Sync + 'static {
    fn index(
        &self,
        root: &Path,
        store: &mut Store,
        events: &dyn Fn(IndexEvent),
        cancel: &AtomicBool,
    ) -> Result<IndexSummary>;
}

/// The real pipeline.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColdIndex {
    /// Parse and history workers; 0 is the core count minus one (SDD 18.6),
    /// which leaves a core for the main thread.
    pub threads: usize,
}

impl Pipeline for ColdIndex {
    fn index(
        &self,
        root: &Path,
        store: &mut Store,
        events: &dyn Fn(IndexEvent),
        cancel: &AtomicBool,
    ) -> Result<IndexSummary> {
        let mut opts = IndexOptions::new(root);
        opts.threads = self.threads;
        index_cold(&opts, store, events, cancel)
    }
}
