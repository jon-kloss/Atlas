//! The highlight set (#348, decision 0038, `docs/research/usability-ideas.md`
//! section 5): a set of files lit on the map in their lens colour while
//! everything else dims toward the theme ground.
//!
//! It is drawn as a temporary lens: the worker builds the shown lens's set
//! again with the files outside the highlight dimmed
//! ([`crate::lens::rebuild_lens_set_lit`]) and blends to it with the usual
//! 400 ms lens blend, so there is no new shader path and no extra instance
//! or draw call. Heights stay the lens's own, so the skyline does not move.
//!
//! Members are named by node id, so a set survives updates that add, remove
//! or reorder files; a city without node ids (synthetic) names them by file
//! index instead.

use std::sync::Arc;

use std::fmt::Write as _;

use atlas_core::NodeId;
use atlas_layout::City;

use crate::labels::{Floor, LabelKind, LabelSource, LabelTarget};

/// The files to light.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HighlightSet {
    /// File node ids, sorted and without repeats ([`HighlightSet::nodes`]).
    /// Ids that name no building are ignored.
    Nodes(Arc<[NodeId]>),
    /// File indices in [`City::buildings`] order, sorted and without
    /// repeats, for a city without node ids. Indices past the end are
    /// ignored.
    Files(Arc<[u32]>),
    /// File node ids with a strength tier each (#449: blast radius by
    /// depth), sorted by id without repeats ([`HighlightSet::tiered`]).
    /// Tier 0 is drawn brightest ([`crate::lens::TIER_DIM`]).
    Tiered(Arc<[(NodeId, u8)]>),
}

impl HighlightSet {
    /// A set of node ids, in any order.
    #[must_use]
    pub fn nodes(mut ids: Vec<NodeId>) -> HighlightSet {
        ids.sort_unstable();
        ids.dedup();
        HighlightSet::Nodes(ids.into())
    }

    /// A set of file indices, in any order.
    #[must_use]
    pub fn files(mut files: Vec<u32>) -> HighlightSet {
        files.sort_unstable();
        files.dedup();
        HighlightSet::Files(files.into())
    }

    /// A set of node ids with a tier each, in any order. An id named twice
    /// keeps its lowest (brightest) tier.
    #[must_use]
    pub fn tiered(mut ids: Vec<(NodeId, u8)>) -> HighlightSet {
        ids.sort_unstable();
        ids.dedup_by_key(|(id, _)| *id);
        HighlightSet::Tiered(ids.into())
    }

    /// One entry per building of `city`: its tier, 0 for a building outside
    /// the set. `None` for a set without tiers.
    #[must_use]
    pub fn tiers(&self, city: &City) -> Option<Vec<u8>> {
        let HighlightSet::Tiered(ids) = self else {
            return None;
        };
        Some(
            city.building_nodes
                .iter()
                .map(|id| {
                    ids.binary_search_by_key(id, |&(n, _)| n)
                        .map_or(0, |i| ids[i].1)
                })
                .chain(std::iter::repeat(0))
                .take(city.buildings.len())
                .collect(),
        )
    }

    /// One entry per building of `city`: whether it is lit.
    #[must_use]
    pub fn mask(&self, city: &City) -> Vec<bool> {
        let n = city.buildings.len();
        let mut mask = vec![false; n];
        match self {
            HighlightSet::Nodes(ids) => {
                for (m, id) in mask.iter_mut().zip(&city.building_nodes) {
                    *m = ids.binary_search(id).is_ok();
                }
            }
            HighlightSet::Files(files) => {
                for &f in files.iter() {
                    if let Some(m) = mask.get_mut(f as usize) {
                        *m = true;
                    }
                }
            }
            HighlightSet::Tiered(ids) => {
                for (m, id) in mask.iter_mut().zip(&city.building_nodes) {
                    *m = ids.binary_search_by_key(id, |&(n, _)| n).is_ok();
                }
            }
        }
        mask
    }
}

/// How many lit files are where: for district and region labels ("db · 21",
/// section 5.2) and the legend line (5.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightCounts {
    /// Lit files on the map.
    pub lit: u32,
    /// Lit files per district, in [`City::districts`] order.
    pub districts: Vec<u32>,
    /// Lit files per region, in [`City::regions`] order (empty when the city
    /// has none).
    pub regions: Vec<u32>,
}

impl HighlightCounts {
    /// Counts `mask` (one entry per building) over `city`'s containers.
    #[must_use]
    pub fn new(city: &City, mask: &[bool]) -> HighlightCounts {
        let mut c = HighlightCounts {
            lit: 0,
            districts: vec![0; city.districts.len()],
            regions: vec![0; city.regions.len()],
        };
        for (b, _) in city.buildings.iter().zip(mask).filter(|&(_, &m)| m) {
            c.lit += 1;
            let Some(d) = city
                .modules
                .get(b.module as usize)
                .map(|m| m.parent as usize)
            else {
                continue;
            };
            if let Some(n) = c.districts.get_mut(d) {
                *n += 1;
            }
            if let Some(n) = city
                .districts
                .get(d)
                .and_then(|x| c.regions.get_mut(x.parent as usize))
            {
                *n += 1;
            }
        }
        c
    }

    /// Districts with at least one lit file.
    #[must_use]
    pub fn lit_districts(&self) -> u32 {
        self.districts.iter().filter(|&&n| n > 0).count() as u32
    }
}

/// A label source with the highlight's counts after district and region
/// names: "db · 21" (section 5.2). Districts with no lit file keep their
/// plain name. Uses no extra label slot: only the text changes.
pub struct CountedLabels<'a> {
    pub inner: &'a dyn LabelSource,
    pub counts: &'a HighlightCounts,
}

impl LabelSource for CountedLabels<'_> {
    fn id(&self, kind: LabelKind, index: u32) -> u64 {
        self.inner.id(kind, index)
    }

    fn text(&self, target: LabelTarget, out: &mut String) {
        self.inner.text(target, out);
        let counts = match target.kind {
            LabelKind::District => &self.counts.districts,
            LabelKind::Region => &self.counts.regions,
            _ => return,
        };
        if let Some(&n) = counts.get(target.index as usize)
            && n > 0
            && !out.is_empty()
        {
            let _ = write!(out, " \u{b7} {n}");
        }
    }

    fn floors(&self, file: u32, out: &mut Vec<Floor>) {
        self.inner.floors(file, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_layout::grid::Rect;
    use atlas_layout::model::{Building, Container, NONE};

    fn container(parent: u32) -> Container {
        Container {
            rect: Rect {
                col: 0,
                row: 0,
                w: 1,
                h: 1,
            },
            parent,
            first_child: 0,
            child_count: 0,
        }
    }

    fn building(module: u32) -> Building {
        Building {
            col: 0,
            row: 0,
            bucket: 0,
            module,
            height: 1.0,
        }
    }

    /// Two regions, three districts, four modules, six files.
    fn city() -> City {
        City {
            extent: (10, 10),
            regions: vec![container(NONE), container(NONE)],
            districts: vec![container(0), container(0), container(1)],
            modules: vec![container(0), container(1), container(2), container(2)],
            buildings: [0, 0, 1, 2, 3, 3].map(building).to_vec(),
            building_nodes: (10..16).map(NodeId).collect(),
            ..City::default()
        }
    }

    #[test]
    fn nodes_mark_their_buildings_and_ignore_the_rest() {
        let set = HighlightSet::nodes(vec![NodeId(15), NodeId(11), NodeId(11), NodeId(99)]);
        assert_eq!(
            set,
            HighlightSet::nodes(vec![NodeId(99), NodeId(15), NodeId(11)])
        );
        assert_eq!(set.mask(&city()), [false, true, false, false, false, true]);
    }

    #[test]
    fn tiered_sets_mark_their_buildings_with_the_brightest_tier() {
        let set = HighlightSet::tiered(vec![
            (NodeId(15), 2),
            (NodeId(11), 3),
            (NodeId(11), 1),
            (NodeId(99), 0),
        ]);
        assert_eq!(
            set,
            HighlightSet::Tiered(vec![(NodeId(11), 1), (NodeId(15), 2), (NodeId(99), 0)].into())
        );
        assert_eq!(set.mask(&city()), [false, true, false, false, false, true]);
        assert_eq!(set.tiers(&city()), Some(vec![0, 1, 0, 0, 0, 2]));
        assert_eq!(HighlightSet::nodes(vec![NodeId(11)]).tiers(&city()), None);
    }

    #[test]
    fn files_mark_by_index() {
        let set = HighlightSet::files(vec![5, 0, 40]);
        assert_eq!(set.mask(&city()), [true, false, false, false, false, true]);
    }

    #[test]
    fn counts_per_district_and_region() {
        let c = HighlightCounts::new(&city(), &[true, true, false, true, true, false]);
        assert_eq!(c.lit, 4);
        assert_eq!(c.districts, [2, 0, 2]);
        assert_eq!(c.regions, [2, 2]);
        assert_eq!(c.lit_districts(), 2);
        let none = HighlightCounts::new(&city(), &[false; 6]);
        assert_eq!((none.lit, none.lit_districts()), (0, 0));
    }

    #[test]
    fn district_and_region_labels_carry_their_count() {
        let counts = HighlightCounts {
            lit: 3,
            districts: vec![0, 3],
            regions: vec![3],
        };
        let src = crate::labels::SyntheticLabels;
        let counted = CountedLabels {
            inner: &src,
            counts: &counts,
        };
        let text = |s: &dyn LabelSource, kind, index| {
            let mut out = String::new();
            s.text(
                LabelTarget {
                    kind,
                    index,
                    floor: 0,
                },
                &mut out,
            );
            out
        };
        let plain = text(&src, LabelKind::District, 1);
        assert_eq!(
            text(&counted, LabelKind::District, 1),
            format!("{plain} \u{b7} 3")
        );
        // No lit file, an index past the counts, or another kind: unchanged.
        for (kind, index) in [
            (LabelKind::District, 0),
            (LabelKind::District, 9),
            (LabelKind::Module, 1),
            (LabelKind::File, 1),
        ] {
            assert_eq!(text(&counted, kind, index), text(&src, kind, index));
        }
        assert!(text(&counted, LabelKind::Region, 0).ends_with(" \u{b7} 3"));
        assert_eq!(
            counted.id(LabelKind::District, 7),
            src.id(LabelKind::District, 7)
        );
    }

    #[test]
    fn a_city_without_regions_counts_districts_only() {
        let mut city = city();
        city.regions.clear();
        for d in &mut city.districts {
            d.parent = NONE;
        }
        let c = HighlightCounts::new(&city, &[true; 6]);
        assert_eq!(
            (c.lit, c.districts.clone(), c.regions.len()),
            (6, vec![2, 1, 3], 0)
        );
    }
}
