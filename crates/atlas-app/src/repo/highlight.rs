//! The highlight set on the repository thread (#348): the nodes a request
//! names turned into the files to light, and what is lit turned into the
//! legend's numbers, the labels' counts and the minimap's marks.

use std::sync::Arc;

use atlas_core::{NodeId, NodeKind};
use atlas_graph::Graph;
use atlas_layout::City;
use atlas_scene::HighlightCounts;

use crate::session::minimap;
use crate::session::{HighlightAsk, HighlightShown};

/// The request and what was last done with it.
#[derive(Default)]
pub(super) struct HighlightState {
    pub ask: Option<HighlightAsk>,
    /// Counts requests, so a new one is resolved even when equal.
    pub asked: u64,
    /// The request number and scene input version last resolved.
    pub resolved_for: Option<(u64, u64)>,
    /// Nodes of the request that light nothing, as last resolved.
    pub not_on_map: u32,
    /// The request number, scene input version and `not_on_map`, and the
    /// mask, last published.
    #[allow(clippy::type_complexity)]
    pub published: Option<(u64, (u64, u32), Option<Arc<[bool]>>)>,
    /// Counts publications, for the minimap's refetch.
    pub generation: u32,
}

/// The file ids `nodes` light in `graph` (a file itself, a symbol its
/// file), sorted without repeats, and how many light nothing: unknown,
/// not a file or symbol, or a symbol whose file the graph does not hold.
#[must_use]
pub fn resolve(graph: &Graph, nodes: &[NodeId]) -> (Vec<NodeId>, u32) {
    let mut files = Vec::with_capacity(nodes.len());
    let mut missed = 0u32;
    for &id in nodes {
        let file = graph.ix(id).and_then(|n| match graph.kind(n) {
            NodeKind::File => Some(n),
            NodeKind::Symbol => graph.file(n).filter(|&f| graph.kind(f) == NodeKind::File),
            _ => None,
        });
        match file {
            Some(f) => files.push(graph.id(f)),
            None => missed = missed.saturating_add(1),
        }
    }
    files.sort_unstable();
    files.dedup();
    (files, missed)
}

/// What the interface and the map are told about `ask` lit as `lit` (one
/// per building of `city`).
#[must_use]
pub fn shown(
    ask: &HighlightAsk,
    not_on_map: u32,
    city: &City,
    lit: &[bool],
    generation: u32,
) -> HighlightShown {
    let counts = HighlightCounts::new(city, lit);
    HighlightShown {
        info: atlas_api::Highlight {
            label: ask.label.clone(),
            lit: counts.lit,
            districts: counts.lit_districts(),
            not_on_map,
            generation,
        },
        counts: Arc::new(counts),
        marks: minimap::marks(city, lit, generation),
    }
}
