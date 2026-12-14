//! The index pipeline as the repository session calls it. The real one is
//! `atlas_index::index_cold`, the same code path as `atlas index`, followed
//! by the resolve and measure stages as `atlas index --links` runs them
//! (#422, SDD 17.3 "buildings, then connections"); tests put a fake in its
//! place.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_core::Result;
use atlas_graph::Store;
use atlas_index::measure::MeasureSummary;
use atlas_index::{
    IndexEvent, IndexOptions, IndexSummary, LinkEvent, LinkOptions, LinkSummary, index_cold,
    index_links, is_cancelled,
};

/// What a run reports, on the calling thread.
#[derive(Clone, Debug)]
pub enum PipelineEvent {
    /// From the cold index.
    Index(IndexEvent),
    /// From the resolve stage.
    Links(LinkEvent),
    /// The measure stage started.
    Measuring,
}

/// What a run did.
#[derive(Clone, Debug, Default)]
pub struct RunSummary {
    pub index: IndexSummary,
    /// The resolve stage: `None` when links are off, an error message when
    /// it failed (the buildings are kept; the live index links again).
    pub links: Option<std::result::Result<LinkSummary, String>>,
    /// The measure stage, when it ran.
    pub measure: Option<MeasureSummary>,
    /// Resolve and measure stages together, ms.
    pub links_ms: f64,
}

/// Runs one cold index of `root` into `store`. Events go to `events` on the
/// calling thread: the cold index's, ending with its `Finished` or `Failed`
/// as [`index_cold`] documents, then the resolve stage's and `Measuring`.
/// Setting `cancel` stops it.
pub trait Pipeline: Send + Sync + 'static {
    fn index(
        &self,
        root: &Path,
        store: &mut Store,
        events: &dyn Fn(PipelineEvent),
        cancel: &AtomicBool,
    ) -> Result<RunSummary>;
}

/// The real pipeline.
#[derive(Clone, Copy, Debug)]
pub struct ColdIndex {
    /// Parse and history workers; 0 is the core count minus one (SDD 18.6),
    /// which leaves a core for the main thread.
    pub threads: usize,
    /// Parse with references, then resolve and measure (#422). On by
    /// default.
    pub links: bool,
}

impl Default for ColdIndex {
    fn default() -> Self {
        ColdIndex {
            threads: 0,
            links: true,
        }
    }
}

impl Pipeline for ColdIndex {
    fn index(
        &self,
        root: &Path,
        store: &mut Store,
        events: &dyn Fn(PipelineEvent),
        cancel: &AtomicBool,
    ) -> Result<RunSummary> {
        let mut opts = IndexOptions::new(root);
        opts.threads = self.threads;
        opts.refs = self.links;
        let index = index_cold(&opts, store, &|e| events(PipelineEvent::Index(e)), cancel)?;
        let mut run = RunSummary {
            index,
            ..RunSummary::default()
        };
        if !self.links {
            return Ok(run);
        }
        let t = Instant::now();
        let lopts = LinkOptions {
            threads: self.threads,
            // Measured below, so the status line can name the stage.
            measure: false,
            ..LinkOptions::new()
        };
        match index_links(&lopts, store, &|e| events(PipelineEvent::Links(e)), cancel) {
            Ok(s) => {
                run.links = Some(Ok(s));
                events(PipelineEvent::Measuring);
                match atlas_index::measure::measure(store, self.threads) {
                    Ok(m) => run.measure = Some(m),
                    // Stale measures are measured again by the live index.
                    Err(e) => run.links = Some(Err(format!("measure: {e}"))),
                }
            }
            Err(e) if is_cancelled(&e) => return Err(e),
            Err(e) => run.links = Some(Err(e.to_string())),
        }
        run.links_ms = t.elapsed().as_secs_f64() * 1e3;
        Ok(run)
    }
}
