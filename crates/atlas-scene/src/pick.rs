//! Pick words (#109): what the `id` field of every instance record holds,
//! and the node ids they name.
//!
//! A pick word is `kind << 28 | index`: the kind of thing drawn
//! ([`PickKind`]) and its index: a building's stable id
//! ([`crate::BuildingIds`], #234), or a module, district or region index in
//! the city ([`atlas_layout::City`]). `0` is nothing: no kind is 0. A
//! building carries its file's id, a merged block or a plate the module,
//! district or region it stands for (a region block of a district that has
//! no region carries that district). The renderer writes the word of the
//! instance under the cursor into its id buffer and [`PickNodes`] turns it
//! back into a [`NodeId`].

pub use atlas_core::NodeId;
use atlas_layout::City;

use crate::ids::BuildingIds;

/// Bits of a pick word above the index.
pub const KIND_SHIFT: u32 = 28;
/// Bits of a pick word that hold the index.
pub const INDEX_MASK: u32 = (1 << KIND_SHIFT) - 1;

/// What a pick word names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum PickKind {
    /// A file: a building.
    File = 1,
    /// A module: a merged module block or a module plate.
    Module = 2,
    /// A district: a merged district block or a district plate.
    District = 3,
    /// A region: a merged region block or a region plate.
    Region = 4,
}

impl PickKind {
    /// The kind stored as `n`, if any.
    #[must_use]
    pub const fn from_u32(n: u32) -> Option<PickKind> {
        match n {
            1 => Some(PickKind::File),
            2 => Some(PickKind::Module),
            3 => Some(PickKind::District),
            4 => Some(PickKind::Region),
            _ => None,
        }
    }
}

/// Most things of one kind a pick word can name: 2^28 (268,435,456).
pub const MAX_COUNT: usize = INDEX_MASK as usize + 1;

/// The pick word of `index` of `kind`, or `None` when the index does not
/// fit in 28 bits.
#[must_use]
pub const fn try_word(kind: PickKind, index: u32) -> Option<u32> {
    if index > INDEX_MASK {
        None
    } else {
        Some((kind as u32) << KIND_SHIFT | index)
    }
}

/// The pick word of `index` of `kind`.
///
/// # Panics
/// When `index` does not fit in 28 bits: never wrapped into another
/// item's word. [`check_count`] refuses such a city before any word is
/// made.
#[must_use]
pub const fn word(kind: PickKind, index: u32) -> u32 {
    match try_word(kind, index) {
        Some(w) => w,
        None => panic!("pick index does not fit in 28 bits"),
    }
}

/// `count` things of `kind` are too many for pick words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooManyToPick {
    pub kind: PickKind,
    pub count: usize,
}

impl std::fmt::Display for TooManyToPick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {:?} items, more than the {MAX_COUNT} a pick word can name",
            self.count, self.kind
        )
    }
}

impl std::error::Error for TooManyToPick {}

/// Whether `count` things of `kind` can each have a pick word.
///
/// # Errors
/// [`TooManyToPick`] above [`MAX_COUNT`].
pub const fn check_count(kind: PickKind, count: usize) -> Result<(), TooManyToPick> {
    if count > MAX_COUNT {
        Err(TooManyToPick { kind, count })
    } else {
        Ok(())
    }
}

/// The kind and index of a pick word; `None` for 0 or an unknown kind.
#[must_use]
pub const fn split(word: u32) -> Option<(PickKind, u32)> {
    match PickKind::from_u32(word >> KIND_SHIFT) {
        Some(kind) => Some((kind, word & INDEX_MASK)),
        None => None,
    }
}

/// The node id behind every index a pick word can carry, copied from the
/// city the scene was built from so a pick resolves against the scene
/// version it was drawn with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PickNodes {
    /// By building id ([`crate::SceneData::ids`]): the file's entry of
    /// [`City::building_nodes`], or [`PickNodes::FREED`] for an id no file
    /// has. Empty for a city without node ids.
    pub files: Vec<NodeId>,
    /// By module index ([`City::module_nodes`]).
    pub modules: Vec<NodeId>,
    /// By district index ([`City::district_nodes`]).
    pub districts: Vec<NodeId>,
    /// By region index ([`City::region_nodes`]).
    pub regions: Vec<NodeId>,
}

/// The file node table of `city` by building id.
fn files_by_id(city: &City, ids: &BuildingIds) -> Vec<NodeId> {
    let nodes = &city.building_nodes;
    if nodes.len() != ids.files() {
        return Vec::new();
    }
    if ids.is_identity() {
        return nodes.clone();
    }
    (0..ids.id_count() as u32)
        .map(|id| ids.file(id).map_or(PickNodes::FREED, |f| nodes[f as usize]))
        .collect()
}

impl PickNodes {
    /// What [`PickNodes::files`] holds for an id no file has. Never a node
    /// [`PickNodes::node`] returns.
    pub const FREED: NodeId = NodeId(u64::MAX);

    /// The node tables of `city`, whose files have the building ids `ids`.
    #[must_use]
    pub fn of(city: &City, ids: &BuildingIds) -> PickNodes {
        PickNodes {
            files: files_by_id(city, ids),
            modules: city.module_nodes.clone(),
            districts: city.district_nodes.clone(),
            regions: city.region_nodes.clone(),
        }
    }

    /// Whether the tables are those of `city` with ids `ids`.
    #[must_use]
    pub fn is_of(&self, city: &City, ids: &BuildingIds) -> bool {
        self.modules == city.module_nodes
            && self.districts == city.district_nodes
            && self.regions == city.region_nodes
            && if ids.is_identity() {
                self.files == city.building_nodes
            } else if city.building_nodes.len() == ids.files() {
                self.files.len() == ids.id_count()
                    && self.files.iter().enumerate().all(|(id, &n)| {
                        ids.file(id as u32).map_or(n == PickNodes::FREED, |f| {
                            city.building_nodes[f as usize] == n
                        })
                    })
            } else {
                self.files.is_empty()
            }
    }

    /// The node `index` of `kind` names, if the tables hold it.
    #[must_use]
    pub fn node(&self, kind: PickKind, index: u32) -> Option<NodeId> {
        let table = match kind {
            PickKind::File => &self.files,
            PickKind::Module => &self.modules,
            PickKind::District => &self.districts,
            PickKind::Region => &self.regions,
        };
        table
            .get(index as usize)
            .copied()
            .filter(|&n| kind != PickKind::File || n != PickNodes::FREED)
    }

    /// Heap bytes of the tables.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        (self.files.capacity()
            + self.modules.capacity()
            + self.districts.capacity()
            + self.regions.capacity())
            * size_of::<NodeId>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_round_trip() {
        for kind in [
            PickKind::File,
            PickKind::Module,
            PickKind::District,
            PickKind::Region,
        ] {
            for index in [0, 1, 41, INDEX_MASK] {
                let w = word(kind, index);
                assert_ne!(w, 0);
                assert_eq!(split(w), Some((kind, index)));
            }
        }
        assert_eq!(split(0), None);
        assert_eq!(split(INDEX_MASK), None);
        // The 28-bit edge: the last index fits, the next is refused.
        assert_eq!(word(PickKind::Region, INDEX_MASK), 0x4FFF_FFFF);
        assert_eq!(try_word(PickKind::File, INDEX_MASK + 1), None);
        assert_eq!(check_count(PickKind::File, MAX_COUNT), Ok(()));
        assert_eq!(
            check_count(PickKind::Module, MAX_COUNT + 1),
            Err(TooManyToPick {
                kind: PickKind::Module,
                count: MAX_COUNT + 1
            })
        );
        assert_eq!(split(5 << KIND_SHIFT), None);
        assert_eq!(word(PickKind::File, 7), 0x1000_0007);
    }

    #[test]
    #[should_panic(expected = "28 bits")]
    fn an_index_past_28_bits_is_an_error_not_a_wrap() {
        let _ = word(PickKind::File, INDEX_MASK + 1);
    }

    #[test]
    fn nodes_resolve_by_kind() {
        let p = PickNodes {
            files: vec![NodeId(10), NodeId(11)],
            modules: vec![NodeId(20)],
            districts: vec![NodeId(30)],
            regions: vec![],
        };
        assert_eq!(p.node(PickKind::File, 1), Some(NodeId(11)));
        assert_eq!(p.node(PickKind::Module, 0), Some(NodeId(20)));
        assert_eq!(p.node(PickKind::District, 0), Some(NodeId(30)));
        assert_eq!(p.node(PickKind::Region, 0), None);
        assert_eq!(p.node(PickKind::File, 2), None);
    }

    #[test]
    fn files_are_keyed_by_building_id() {
        let city = City {
            building_nodes: vec![NodeId(10), NodeId(11), NodeId(12)],
            ..City::default()
        };
        // File 1 removed: ids 0 and 2 stay, id 1 is freed.
        let ids = BuildingIds::identity(3).follow(&[0, 2]);
        let less = City {
            building_nodes: vec![NodeId(10), NodeId(12)],
            ..City::default()
        };
        let p = PickNodes::of(&less, &ids);
        assert_eq!(p.files, vec![NodeId(10), PickNodes::FREED, NodeId(12)]);
        assert_eq!(p.node(PickKind::File, 1), None);
        assert_eq!(p.node(PickKind::File, 2), Some(NodeId(12)));
        assert!(p.is_of(&less, &ids));
        assert!(!p.is_of(&city, &BuildingIds::identity(3)));
        // No node ids: no file table.
        let bare = City::default();
        assert!(
            PickNodes::of(&bare, &BuildingIds::identity(0))
                .files
                .is_empty()
        );
    }
}
