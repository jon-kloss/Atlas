//! A [`RibbonTable`] from the in-memory graph, and patched from an
//! [`EdgeDelta`] (desktop only, like [`crate::from_graph`]).

use atlas_core::EdgeKind;
use atlas_graph::{EdgeDelta, Graph, Ix};

use super::{RibbonEdge, RibbonError, RibbonTable};
use crate::from_graph::OwnedSceneInput;

/// Whether a highway bundles edges of `kind`. Highways are dependency
/// connections; changes-with arcs are a separate History-lens mark (SDD
/// 6.1), so they never count, and history landing does not move a highway.
/// Tests edges still count, as the SDD does not say otherwise.
fn is_highway_kind(kind: EdgeKind) -> bool {
    kind != EdgeKind::ChangesWith
}

/// The file-grain edges out of `file` whose both ends are buildings of
/// `input`. Edges to anything without a building (a file with no plot, a
/// container) are left out.
#[must_use]
pub fn edges_of(graph: &Graph, input: &OwnedSceneInput, file: Ix) -> Vec<RibbonEdge> {
    let Some(src) = input.building_of(file) else {
        return Vec::new();
    };
    let out = &graph.out;
    out.row(file)
        .filter_map(|i| {
            if !is_highway_kind(out.kind[i]) {
                return None;
            }
            let dst = input.building_of(out.target[i])?;
            Some(RibbonEdge {
                src,
                dst,
                kind: out.kind[i],
                confidence: out.confidence[i],
                count: out.count[i],
            })
        })
        .collect()
}

/// Every file-grain edge of `graph` between two buildings of `input`, in
/// building order.
pub fn all_edges<'a>(
    graph: &'a Graph,
    input: &'a OwnedSceneInput,
) -> impl Iterator<Item = RibbonEdge> + 'a {
    input
        .graph_ix
        .iter()
        .flat_map(move |&ix| edges_of(graph, input, ix))
}

/// The table of every edge of `graph` over the city of `input`. `hubs` are
/// graph indexes of hub files (for example from `atlas_graph::query::hubs`);
/// those without a building are ignored.
#[must_use]
pub fn table_from_graph(graph: &Graph, input: &OwnedSceneInput, hubs: &[Ix]) -> RibbonTable {
    let hubs: Vec<u32> = hubs.iter().filter_map(|&h| input.building_of(h)).collect();
    RibbonTable::build(&input.source.city, all_edges(graph, input), &hubs)
}

/// Patches `table` with `delta`. `before` is the graph as it was before
/// [`Graph::apply_edges`] took the same delta: each listed source's old row
/// is read from it and replaced with the new list. A destination that has
/// no building is left out, as [`edges_of`] leaves it out.
pub fn apply_delta(
    table: &mut RibbonTable,
    before: &Graph,
    input: &OwnedSceneInput,
    delta: &EdgeDelta,
) -> Result<(), RibbonError> {
    let mut old = Vec::new();
    let mut new = Vec::new();
    for (src, list) in &delta.files {
        let Some(ix) = before.ix(*src) else {
            continue;
        };
        let Some(b) = input.building_of(ix) else {
            continue;
        };
        old.extend(edges_of(before, input, ix));
        new.extend(list.iter().filter_map(|e| {
            if !is_highway_kind(e.kind) {
                return None;
            }
            let dst = input.building_of(before.ix(e.dst)?)?;
            Some(RibbonEdge {
                src: b,
                dst,
                kind: e.kind,
                confidence: e.confidence,
                count: e.count,
            })
        }));
    }
    table.apply(&input.source.city, &old, &new)
}
