//! The laid-out city: input tree, [`Layout`] and the flat [`City`] arrays.
//!
//! [`ContainerIn`] is what the packer (#88) reads, [`Layout`] is what it
//! writes and what the lock file (#89) stores, and [`City`] is the flat,
//! index-linked form that [`crate::TileTree`] and the scene read.
//!
//! Nothing here iterates a hash map: every vector is sorted, so output is
//! identical on every system. No heights live here that reach a lock.

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};

/// "No parent" in [`Container::parent`].
pub const NONE: u32 = u32::MAX;

/// Level of a container, outermost first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContainerKind {
    City,
    Region,
    District,
    Module,
}

/// Role of a container, in the order of SDD 4.3 step 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    ClientOrApp,
    Service,
    Library,
    Data,
    InfraOrTooling,
}

/// What a file is measured in: lines of text, or bytes for assets (SDD 4.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// Non-blank, non-comment lines.
    Lines(u32),
    AssetBytes(u64),
}

/// A file to place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIn {
    pub id: NodeId,
    pub measure: Measure,
    /// Unix seconds of the first commit that added the file.
    pub first_commit: i64,
    /// Repository-relative path, compared by bytes (SDD 21).
    pub path: Vec<u8>,
}

/// A container to place, with its children. The input of the packer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerIn {
    pub id: NodeId,
    pub kind: ContainerKind,
    pub role: Role,
    pub pinned_order: Option<u32>,
    pub first_commit: i64,
    pub path: Vec<u8>,
    pub children: Vec<ContainerIn>,
    pub files: Vec<FileIn>,
}

/// A placed file: a plot of `bucket.side()` cells square at (`col`, `row`),
/// absolute city cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlotRec {
    pub node: NodeId,
    /// The module that holds the file.
    pub parent: NodeId,
    pub col: u32,
    pub row: u32,
    pub bucket: Bucket,
}

/// A placed container. `rect` is in absolute city cells and includes the
/// one-cell border (SDD 4.3 step 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerRec {
    pub node: NodeId,
    pub kind: ContainerKind,
    pub parent: Option<NodeId>,
    pub rect: Rect,
}

/// An annex (SDD 4.3 rule 4): a second rectangle of `container`, at
/// (`col`, `row`) in absolute city cells, `w` by `h` cells including its
/// one-cell border. One lock-file line each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnnexRec {
    pub annex: NodeId,
    /// The container of the tree that the annex belongs to.
    pub container: NodeId,
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
}

impl AnnexRec {
    /// The annex rectangle, border included.
    #[must_use]
    pub fn rect(&self) -> Rect {
        Rect {
            col: self.col,
            row: self.row,
            w: self.w,
            h: self.h,
        }
    }
}

/// A laid-out city. Every vector is sorted by [`NodeId`].
///
/// An annex is listed twice: in `annexes`, which says which container it
/// belongs to (the lock-file record), and in `containers` as an ordinary
/// container rectangle of its container's kind, whose parent is the
/// rectangle it lies in (its container's parent, or an annex of that
/// parent). Consumers that do not know annexes see a container with no
/// counterpart in the tree. A file in an annex has the annex as its
/// `parent`; [`Layout::owner`] gives the container of the tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// East-west and north-south size in cells.
    pub extent: (u32, u32),
    pub containers: Vec<ContainerRec>,
    pub plots: Vec<PlotRec>,
    pub annexes: Vec<AnnexRec>,
}

impl Layout {
    /// Sorts both vectors by node id. Ids are unique; with duplicates the
    /// order of equal ids follows the input.
    #[must_use]
    pub fn new(
        extent: (u32, u32),
        mut containers: Vec<ContainerRec>,
        mut plots: Vec<PlotRec>,
    ) -> Layout {
        containers.sort_by_key(|c| c.node);
        plots.sort_by_key(|p| p.node);
        Layout {
            extent,
            containers,
            plots,
            annexes: Vec::new(),
        }
    }

    /// Adds annex records, as read from a lock file, and the container
    /// record of every annex that has none: kind of its container, parent
    /// the rectangle of its container's parent (or of an annex of that
    /// parent) that holds it. Records whose container is unknown, or that
    /// no such rectangle holds, get no container record; building a
    /// [`crate::LiveLayout`] from the result reports them.
    #[must_use]
    pub fn with_annexes(mut self, mut annexes: Vec<AnnexRec>) -> Layout {
        annexes.sort_by_key(|a| a.annex);
        self.annexes = annexes;
        // An annex can lie in an annex of its parent: repeat until no
        // record is added.
        loop {
            let mut added = None;
            for a in &self.annexes {
                if self.container(a.annex).is_some() {
                    continue;
                }
                let Some(owner) = self.container(a.container) else {
                    continue;
                };
                // The container may itself lie in an annex of its parent.
                let Some(parent) = owner.parent.map(|p| self.owner(p)) else {
                    continue;
                };
                let rect = a.rect();
                let host = std::iter::once(parent)
                    .chain(
                        self.annexes
                            .iter()
                            .filter(|p| p.container == parent)
                            .map(|p| p.annex),
                    )
                    .find(|&h| self.container(h).is_some_and(|c| inner(c).contains(rect)));
                if let Some(host) = host {
                    added = Some(ContainerRec {
                        node: a.annex,
                        kind: owner.kind,
                        parent: Some(host),
                        rect,
                    });
                    break;
                }
            }
            let Some(rec) = added else { break };
            let i = self.containers.partition_point(|c| c.node < rec.node);
            self.containers.insert(i, rec);
        }
        self
    }

    /// The annex record with this id, by binary search.
    #[must_use]
    pub fn annex(&self, id: NodeId) -> Option<&AnnexRec> {
        let i = self.annexes.binary_search_by_key(&id, |a| a.annex).ok()?;
        Some(&self.annexes[i])
    }

    /// The container of the tree that rectangle `id` belongs to: the
    /// container an annex extends, or `id` itself.
    #[must_use]
    pub fn owner(&self, id: NodeId) -> NodeId {
        self.annex(id).map_or(id, |a| a.container)
    }

    /// Annex records without their container rectangles: `containers` holds
    /// only containers of the tree. What a lock file stores.
    #[must_use]
    pub fn tree_containers(&self) -> Vec<ContainerRec> {
        self.containers
            .iter()
            .filter(|c| self.annex(c.node).is_none())
            .copied()
            .collect()
    }

    /// The container with this id, by binary search.
    #[must_use]
    pub fn container(&self, id: NodeId) -> Option<&ContainerRec> {
        let i = self.containers.binary_search_by_key(&id, |c| c.node).ok()?;
        Some(&self.containers[i])
    }

    /// The plot of the file with this id, by binary search.
    #[must_use]
    pub fn plot(&self, id: NodeId) -> Option<&PlotRec> {
        let i = self.plots.binary_search_by_key(&id, |p| p.node).ok()?;
        Some(&self.plots[i])
    }
}

/// The area children may use: the root has no border, every other container
/// a one-cell border.
fn inner(c: &ContainerRec) -> Rect {
    if c.parent.is_none() {
        c.rect
    } else {
        c.rect.inner()
    }
}

/// A region, district or module. `rect` includes the one-cell border (SDD 4.3
/// step 4); the contents live in `rect.inner()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Container {
    pub rect: Rect,
    /// Index of the parent in the array one level up ([`NONE`] for a region,
    /// or when the parent is missing).
    pub parent: u32,
    /// Index of the first child, in the array one level down: a district for
    /// a region, a module for a district, a building for a module.
    pub first_child: u32,
    pub child_count: u32,
}

/// One file. `col` and `row` are the plot's top-left cell in absolute city
/// cells; the plot is `Bucket(bucket).side()` cells square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Building {
    pub col: u32,
    pub row: u32,
    pub bucket: u8,
    pub module: u32,
    /// Height in cell units, 1 to 40 (SDD 4.1).
    pub height: f32,
}

/// Flat index-linked arrays of a city: what the tile tree and the scene read.
/// The `*_nodes` vectors give each entry's [`NodeId`]; they are empty for a
/// synthetic city.
#[derive(Clone, Debug, Default)]
pub struct City {
    /// East-west and north-south size of the city in cells.
    pub extent: (u32, u32),
    pub regions: Vec<Container>,
    pub districts: Vec<Container>,
    pub modules: Vec<Container>,
    pub buildings: Vec<Building>,
    pub region_nodes: Vec<NodeId>,
    pub district_nodes: Vec<NodeId>,
    pub module_nodes: Vec<NodeId>,
    pub building_nodes: Vec<NodeId>,
}

/// Pairs each record with its parent's index (or [`NONE`]), sorted by
/// (parent index, node id).
fn order<'a>(
    recs: Vec<&'a ContainerRec>,
    parent_idx: &dyn Fn(NodeId) -> Option<u32>,
) -> Vec<(u32, &'a ContainerRec)> {
    let mut v: Vec<(u32, &ContainerRec)> = recs
        .into_iter()
        .map(|c| (c.parent.and_then(parent_idx).unwrap_or(NONE), c))
        .collect();
    v.sort_by_key(|&(p, c)| (p, c.node));
    v
}

impl From<&Layout> for City {
    /// Orders each level by (parent index, node id), so children of one
    /// parent are contiguous. A container whose parent is not exactly one
    /// level up gets parent [`NONE`]. Heights are 1.0: they come from the
    /// scene, not the layout. A plot whose module is unknown gets module
    /// [`NONE`]; callers that index `modules` with it must check for that.
    /// `containers` and `plots` must be sorted (use [`Layout::new`]).
    fn from(l: &Layout) -> City {
        debug_assert!(
            l.containers.windows(2).all(|w| w[0].node <= w[1].node)
                && l.plots.windows(2).all(|w| w[0].node <= w[1].node),
            "Layout must be sorted by node id; build it with Layout::new"
        );
        let level = |kind: ContainerKind| -> Vec<&ContainerRec> {
            l.containers.iter().filter(|c| c.kind == kind).collect()
        };
        // Regions: sorted by node id already (the filter keeps the order).
        let regions_in = level(ContainerKind::Region);
        let region_nodes: Vec<NodeId> = regions_in.iter().map(|c| c.node).collect();
        let region_idx = |id: NodeId| region_nodes.binary_search(&id).ok().map(|i| i as u32);

        let districts_o = order(level(ContainerKind::District), &region_idx);
        let district_nodes: Vec<NodeId> = districts_o.iter().map(|(_, c)| c.node).collect();
        let mut dsorted: Vec<(NodeId, u32)> = district_nodes
            .iter()
            .enumerate()
            .map(|(i, &n)| (n, i as u32))
            .collect();
        dsorted.sort();
        let district_idx = |id: NodeId| {
            dsorted
                .binary_search_by_key(&id, |&(n, _)| n)
                .ok()
                .map(|i| dsorted[i].1)
        };

        let modules_o = order(level(ContainerKind::Module), &district_idx);
        let module_nodes: Vec<NodeId> = modules_o.iter().map(|(_, c)| c.node).collect();
        let mut msorted: Vec<(NodeId, u32)> = module_nodes
            .iter()
            .enumerate()
            .map(|(i, &n)| (n, i as u32))
            .collect();
        msorted.sort();
        let module_idx = |id: NodeId| {
            msorted
                .binary_search_by_key(&id, |&(n, _)| n)
                .ok()
                .map(|i| msorted[i].1)
        };

        let mut plots: Vec<(u32, &PlotRec)> = l
            .plots
            .iter()
            .map(|p| (module_idx(p.parent).unwrap_or(NONE), p))
            .collect();
        plots.sort_by_key(|&(m, p)| (m, p.node));

        // Child ranges: children are contiguous per parent.
        let ranges = |parents: &[u32], parent_count: usize| -> Vec<(u32, u32)> {
            let mut r = vec![(0u32, 0u32); parent_count];
            for (i, &p) in parents.iter().enumerate() {
                if p == NONE {
                    continue;
                }
                let e = &mut r[p as usize];
                if e.1 == 0 {
                    e.0 = i as u32;
                }
                e.1 += 1;
            }
            r
        };
        let d_parents: Vec<u32> = districts_o.iter().map(|&(p, _)| p).collect();
        let m_parents: Vec<u32> = modules_o.iter().map(|&(p, _)| p).collect();
        let b_parents: Vec<u32> = plots.iter().map(|&(p, _)| p).collect();
        let r_kids = ranges(&d_parents, regions_in.len());
        let d_kids = ranges(&m_parents, districts_o.len());
        let m_kids = ranges(&b_parents, modules_o.len());

        let container = |c: &ContainerRec, parent: u32, kids: (u32, u32)| Container {
            rect: c.rect,
            parent,
            first_child: kids.0,
            child_count: kids.1,
        };
        City {
            extent: l.extent,
            regions: regions_in
                .iter()
                .enumerate()
                .map(|(i, c)| container(c, NONE, r_kids[i]))
                .collect(),
            districts: districts_o
                .iter()
                .enumerate()
                .map(|(i, &(p, c))| container(c, p, d_kids[i]))
                .collect(),
            modules: modules_o
                .iter()
                .enumerate()
                .map(|(i, &(p, c))| container(c, p, m_kids[i]))
                .collect(),
            buildings: plots
                .iter()
                .map(|&(m, p)| Building {
                    col: p.col,
                    row: p.row,
                    bucket: p.bucket.0,
                    module: m,
                    height: 1.0,
                })
                .collect(),
            region_nodes,
            district_nodes,
            module_nodes,
            building_nodes: plots.iter().map(|&(_, p)| p.node).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(col: u32, row: u32, w: u32, h: u32) -> Rect {
        Rect { col, row, w, h }
    }

    fn sample() -> Layout {
        let c = |n: u64, kind, parent: Option<u64>, r| ContainerRec {
            node: NodeId(n),
            kind,
            parent: parent.map(NodeId),
            rect: r,
        };
        let p = |n: u64, parent: u64, col, row, b| PlotRec {
            node: NodeId(n),
            parent: NodeId(parent),
            col,
            row,
            bucket: Bucket(b),
        };
        Layout::new(
            (30, 20),
            vec![
                c(50, ContainerKind::Module, Some(20), rect(12, 1, 8, 8)),
                c(20, ContainerKind::District, Some(10), rect(0, 0, 30, 20)),
                c(10, ContainerKind::Region, Some(1), rect(0, 0, 30, 20)),
                c(1, ContainerKind::City, None, rect(0, 0, 30, 20)),
                c(40, ContainerKind::Module, Some(20), rect(1, 1, 8, 8)),
            ],
            vec![
                p(103, 50, 13, 2, 2),
                p(101, 40, 2, 2, 0),
                p(102, 40, 3, 2, 1),
            ],
        )
    }

    #[test]
    fn layout_is_sorted_and_indexed() {
        let l = sample();
        assert!(l.containers.windows(2).all(|w| w[0].node < w[1].node));
        assert!(l.plots.windows(2).all(|w| w[0].node < w[1].node));
        assert_eq!(l.container(NodeId(40)).unwrap().rect.col, 1);
        assert_eq!(l.plot(NodeId(103)).unwrap().bucket, Bucket(2));
        assert!(l.plot(NodeId(7)).is_none());
    }

    #[test]
    fn round_trip_layout_to_city_keeps_positions() {
        let l = sample();
        let city = City::from(&l);
        assert_eq!(city.extent, (30, 20));
        assert_eq!(city.regions.len(), 1);
        assert_eq!(city.districts.len(), 1);
        assert_eq!(city.modules.len(), 2);
        assert_eq!(city.buildings.len(), 3);
        assert_eq!(city.regions[0].first_child, 0);
        assert_eq!(city.regions[0].child_count, 1);
        assert_eq!(city.districts[0].parent, 0);
        assert_eq!(city.districts[0].child_count, 2);
        // Modules in id order: 40 then 50.
        assert_eq!(city.module_nodes, vec![NodeId(40), NodeId(50)]);
        assert_eq!(
            (city.modules[0].first_child, city.modules[0].child_count),
            (0, 2)
        );
        assert_eq!(
            (city.modules[1].first_child, city.modules[1].child_count),
            (2, 1)
        );
        // Every plot comes back at the same cell, bucket and module.
        for (i, b) in city.buildings.iter().enumerate() {
            let p = l.plot(city.building_nodes[i]).unwrap();
            assert_eq!((b.col, b.row, b.bucket), (p.col, p.row, p.bucket.0));
            assert_eq!(city.module_nodes[b.module as usize], p.parent);
        }
    }

    #[test]
    fn conversion_is_deterministic() {
        let a = City::from(&sample());
        let b = City::from(&sample());
        assert_eq!(a.building_nodes, b.building_nodes);
        assert_eq!(a.modules, b.modules);
    }
}
