//! The focus (#536, SDD 6.5): selecting a building, module, district or
//! floor lights its inbound and outbound connections and dims the rest,
//! with exact ribbons to what it connects to.
//!
//! Pure functions over the in-memory graph and the laid-out city, run on
//! the repository thread (which holds both) when the selection changes:
//!
//! - [`build`] at file grain. A file is its building; a module, district or
//!   region is every building under it, and only edges that leave it count.
//!   A symbol stands in with its file until its own edges arrive.
//! - [`build_symbol`] at symbol grain: a symbol has no edges in memory, so
//!   they are read from the index (open point F of the M2 interface plan:
//!   the first hop from the store). It runs on a worker; its ribbons can
//!   arrive a frame or more after the file's.
//!
//! What a focus lights is the selection's own files plus every file on the
//! far end of a connection; Possible connections count only with the
//! toggle on (SDD 6.2), and changes-with pairs are left out (history, not
//! code: SDD 6.1 draws them with the Git lenses only). The ribbons go through
//! [`atlas_scene::ribbons::focus::focus_ribbons`], so the 150 cap holds and
//! weak far ends are grouped by their container.
//!
//! Later stories add their own focus shapes here (changes-with arcs, a
//! path, a cycle): each is a function from the graph and the city to a
//! [`FocusBuilt`].

use std::sync::Arc;

use atlas_core::{Confidence, NodeId, NodeKind};
use atlas_graph::{Graph, Ix, Store};
use atlas_layout::City;
use atlas_scene::from_graph::OwnedSceneInput;
use atlas_scene::ribbons::focus::{FocusEdge, FocusParams, FocusStats, focus_ribbons};
use atlas_scene::ribbons::{ContainerLevel, ContainerRef, Ribbon};

/// What the session asks the repository thread to focus on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusAsk {
    /// The selection.
    pub node: NodeId,
    /// Light and draw Possible connections too.
    pub include_possible: bool,
}

/// A focus as built: what to light, the ribbons and the counts.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusBuilt {
    /// The files to light, sorted: the focus's own and its neighbours'.
    pub files: Vec<NodeId>,
    /// Strongest first, at most 150.
    pub ribbons: Arc<[Ribbon]>,
    /// For the legend.
    pub lit: atlas_api::FocusLit,
    /// The node's name, for the highlight's label.
    pub label: String,
    pub stats: FocusStats,
}

/// Whether `node` is a symbol of `graph`: its own connections come from
/// the index ([`build_symbol`]).
#[must_use]
pub fn is_symbol(graph: &Graph, node: NodeId) -> bool {
    graph
        .ix(node)
        .is_some_and(|ix| graph.kind(ix) == NodeKind::Symbol)
}

/// The end of the focus on the map and the buildings it holds.
struct End {
    end: ContainerRef,
    buildings: Vec<u32>,
}

/// The buildings under container `c` of `city`, in order, following each
/// container's run of children.
fn buildings_under(city: &City, c: ContainerRef) -> Vec<u32> {
    let run = |first: u32, count: u32| first..first.saturating_add(count);
    let i = c.index() as usize;
    let modules: Vec<u32> = match c.level() {
        ContainerLevel::Building => return vec![c.index()],
        ContainerLevel::Module => vec![c.index()],
        ContainerLevel::District => city
            .districts
            .get(i)
            .map(|d| run(d.first_child, d.child_count).collect())
            .unwrap_or_default(),
        ContainerLevel::Region => city
            .regions
            .get(i)
            .map(|r| {
                run(r.first_child, r.child_count)
                    .filter_map(|d| city.districts.get(d as usize))
                    .flat_map(|d| run(d.first_child, d.child_count))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let n = city.buildings.len() as u32;
    modules
        .into_iter()
        .filter_map(|m| city.modules.get(m as usize))
        .flat_map(|m| run(m.first_child, m.child_count))
        .filter(|&b| b < n)
        .collect()
}

/// Where `node` is on the map: a file's (or a symbol's file's) building, or
/// a container of the city. `None` for a node with no place there.
fn end_of(graph: &Graph, input: &OwnedSceneInput, node: NodeId) -> Option<End> {
    let city = &input.source.city;
    if let Some(ix) = graph.ix(node) {
        let file = match graph.kind(ix) {
            NodeKind::File => Some(ix),
            NodeKind::Symbol => graph.file(ix).filter(|&f| graph.kind(f) == NodeKind::File),
            _ => None,
        };
        if let Some(f) = file {
            let b = input.building_of(f)?;
            return Some(End {
                end: ContainerRef::new(ContainerLevel::Building, b),
                buildings: vec![b],
            });
        }
    }
    // A container: the city names its regions, districts and modules (some
    // made up by the layout, with no node in the graph).
    let find = |nodes: &[NodeId], level| {
        nodes
            .iter()
            .position(|&n| n == node)
            .map(|i| ContainerRef::new(level, i as u32))
    };
    let end = find(&city.module_nodes, ContainerLevel::Module)
        .or_else(|| find(&city.district_nodes, ContainerLevel::District))
        .or_else(|| find(&city.region_nodes, ContainerLevel::Region))?;
    Some(End {
        end,
        buildings: buildings_under(city, end),
    })
}

/// The node's name for the label: the graph's, else empty (a container the
/// layout made up; the legend names the selection itself).
fn label_of(graph: &Graph, node: NodeId) -> String {
    graph
        .ix(node)
        .map(|ix| graph.name(ix).to_owned())
        .unwrap_or_default()
}

/// Collects the edges and neighbours of a focus, then builds it.
struct Collect<'a> {
    city: &'a City,
    include_possible: bool,
    /// One per building: inside the focus.
    inside: Vec<bool>,
    edges: Vec<FocusEdge>,
    /// Far buildings the focus uses, and that use it (with repeats).
    uses: Vec<u32>,
    used_by: Vec<u32>,
}

impl<'a> Collect<'a> {
    fn new(city: &'a City, end: &End, include_possible: bool) -> Self {
        let mut inside = vec![false; city.buildings.len()];
        for &b in &end.buildings {
            inside[b as usize] = true;
        }
        Collect {
            city,
            include_possible,
            inside,
            edges: Vec::new(),
            uses: Vec::new(),
            used_by: Vec::new(),
        }
    }

    fn add(&mut self, other: u32, outbound: bool, e: (atlas_core::EdgeKind, Confidence, u32)) {
        let (kind, confidence, count) = e;
        if self.inside.get(other as usize).is_none_or(|&i| i) {
            return;
        }
        // Changes-with is history, not a connection in the code: its arcs
        // come with the Git lenses (SDD 6.1, story 21).
        if kind == atlas_core::EdgeKind::ChangesWith {
            return;
        }
        if confidence == Confidence::Possible && !self.include_possible {
            return;
        }
        if outbound {
            self.uses.push(other);
        } else {
            self.used_by.push(other);
        }
        self.edges.push(FocusEdge {
            other,
            outbound,
            kind,
            confidence,
            count,
        });
    }

    fn finish(
        mut self,
        graph: &Graph,
        input: &OwnedSceneInput,
        node: NodeId,
        end: &End,
        symbol: bool,
    ) -> FocusBuilt {
        let set = focus_ribbons(
            self.city,
            end.end,
            &self.edges,
            &FocusParams {
                include_possible: self.include_possible,
                ..FocusParams::default()
            },
        );
        for v in [&mut self.uses, &mut self.used_by] {
            v.sort_unstable();
            v.dedup();
        }
        let id = |b: u32| graph.id(input.graph_ix[b as usize]);
        let mut files: Vec<NodeId> = end
            .buildings
            .iter()
            .chain(&self.uses)
            .chain(&self.used_by)
            .map(|&b| id(b))
            .collect();
        files.sort_unstable();
        files.dedup();
        let ribbons: Arc<[Ribbon]> = set.ribbons.into();
        FocusBuilt {
            files,
            lit: atlas_api::FocusLit {
                node: node.into(),
                uses: self.uses.len() as u32,
                used_by: self.used_by.len() as u32,
                ribbons: ribbons.len() as u32,
                grouped: set.stats.grouped > 0 || set.stats.dropped_ends > 0,
                symbol,
            },
            ribbons,
            label: label_of(graph, node),
            stats: set.stats,
        }
    }
}

/// The focus on `ask.node` at file grain. `None` for a node with no place
/// on the map.
#[must_use]
pub fn build(graph: &Graph, input: &OwnedSceneInput, ask: FocusAsk) -> Option<FocusBuilt> {
    let end = end_of(graph, input, ask.node)?;
    let mut c = Collect::new(&input.source.city, &end, ask.include_possible);
    for &b in &end.buildings {
        let Some(&ix) = input.graph_ix.get(b as usize) else {
            continue;
        };
        for (outbound, csr) in [(true, &graph.out), (false, &graph.inc)] {
            for i in csr.row(ix) {
                let Some(other) = input.building_of(csr.target[i]) else {
                    continue;
                };
                c.add(
                    other,
                    outbound,
                    (csr.kind[i], csr.confidence[i], csr.count[i]),
                );
            }
        }
    }
    Some(c.finish(graph, input, ask.node, &end, false))
}

/// The building of the file `id` names: a file, or a symbol's file.
fn building_of_node(graph: &Graph, input: &OwnedSceneInput, id: NodeId) -> Option<u32> {
    let ix: Ix = graph.ix(id)?;
    let file = match graph.kind(ix) {
        NodeKind::File => ix,
        NodeKind::Symbol => graph.file(ix)?,
        _ => return None,
    };
    input.building_of(file)
}

/// The focus on the symbol `ask.node` with its own connections, read from
/// `store`. `Ok(None)` when it is not a symbol with a place on the map.
pub fn build_symbol(
    graph: &Graph,
    input: &OwnedSceneInput,
    store: &Store,
    ask: FocusAsk,
) -> atlas_core::Result<Option<FocusBuilt>> {
    if !is_symbol(graph, ask.node) {
        return Ok(None);
    }
    let Some(end) = end_of(graph, input, ask.node) else {
        return Ok(None);
    };
    let mut c = Collect::new(&input.source.city, &end, ask.include_possible);
    for (outbound, rows) in [
        (true, store.edges_from(ask.node)?),
        (false, store.edges_to(ask.node)?),
    ] {
        for e in rows {
            let other = if outbound { e.dst } else { e.src };
            let Some(b) = building_of_node(graph, input, other) else {
                continue;
            };
            c.add(b, outbound, (e.kind, e.confidence, e.count));
        }
    }
    Ok(Some(c.finish(graph, input, ask.node, &end, true)))
}

#[cfg(test)]
mod tests;
