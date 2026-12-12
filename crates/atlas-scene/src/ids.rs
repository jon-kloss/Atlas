//! Stable building ids (#234): what a building record carries in place of
//! its file's index, so removing or adding a file leaves the records of
//! every other file as they were.
//!
//! A fresh build gives file `i` id `i`. An update follows the ids
//! ([`BuildingIds::follow`], given which old file each new one is; the scene
//! worker matches them by node id): a file that is still there keeps its id, a removed file's id is freed, and an added file takes the
//! lowest free id, or the next new one when none is free. The same sequence
//! of changes therefore always gives the same ids.

/// A file index or id that names nothing: a freed id, or an added file.
pub const FREE: u32 = u32::MAX;

/// The two-way table between file indices ([`atlas_layout::City::buildings`])
/// and stable building ids.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildingIds {
    /// Per file index: its id.
    id_of: Vec<u32>,
    /// Per id: its file index, or [`FREE`]. Never ends with a free id.
    file_of: Vec<u32>,
    /// Every file's id is its index.
    identity: bool,
}

impl BuildingIds {
    /// No files.
    pub const EMPTY: BuildingIds = BuildingIds {
        id_of: Vec::new(),
        file_of: Vec::new(),
        identity: true,
    };

    /// Ids of a fresh build of `n` files: file `i` has id `i`.
    #[must_use]
    pub fn identity(n: usize) -> BuildingIds {
        let v: Vec<u32> = (0..n as u32).collect();
        BuildingIds {
            id_of: v.clone(),
            file_of: v,
            identity: true,
        }
    }

    /// Number of files.
    #[must_use]
    pub fn files(&self) -> usize {
        self.id_of.len()
    }

    /// One past the highest id: the length of a table by id.
    #[must_use]
    pub fn id_count(&self) -> usize {
        self.file_of.len()
    }

    /// The id of file `file`.
    ///
    /// # Panics
    /// When `file` is not below [`BuildingIds::files`].
    #[must_use]
    pub fn id(&self, file: u32) -> u32 {
        self.id_of[file as usize]
    }

    /// The file with id `id`, or `None` for a freed or unknown id.
    #[must_use]
    pub fn file(&self, id: u32) -> Option<u32> {
        self.file_of
            .get(id as usize)
            .copied()
            .filter(|&f| f != FREE)
    }

    /// The ids after a change. `old_of_new[j]` is the index before the
    /// change of new file `j`, or [`FREE`] for a file added by it; every old
    /// index appears at most once, and the old files that do not appear were
    /// removed. Kept files keep their ids; removed files free theirs; added
    /// files, in index order, take the free ids from the lowest up, then new
    /// ones.
    ///
    /// # Panics
    /// When an old index is out of range or appears twice.
    #[must_use]
    pub fn follow(&self, old_of_new: &[u32]) -> BuildingIds {
        let n = old_of_new.len();
        let mut id_of = vec![FREE; n];
        let mut file_of = vec![FREE; self.file_of.len()];
        let mut added = Vec::new();
        for (j, &i) in old_of_new.iter().enumerate() {
            if i == FREE {
                added.push(j);
                continue;
            }
            let id = self.id_of[i as usize];
            assert_eq!(file_of[id as usize], FREE, "old file {i} kept twice");
            file_of[id as usize] = j as u32;
            id_of[j] = id;
        }
        let mut next_free = 0usize;
        for j in added {
            while next_free < file_of.len() && file_of[next_free] != FREE {
                next_free += 1;
            }
            if next_free == file_of.len() {
                file_of.push(FREE);
            }
            file_of[next_free] = j as u32;
            id_of[j] = next_free as u32;
        }
        while file_of.last() == Some(&FREE) {
            file_of.pop();
        }
        let identity =
            file_of.len() == n && id_of.iter().enumerate().all(|(j, &id)| id == j as u32);
        BuildingIds {
            id_of,
            file_of,
            identity,
        }
    }

    /// Whether every file's id is its index, as after a fresh build.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.identity
    }

    /// Heap bytes of the table.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        (self.id_of.capacity() + self.file_of.capacity()) * size_of::<u32>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_maps_both_ways() {
        let ids = BuildingIds::identity(4);
        assert!(ids.is_identity());
        assert_eq!((ids.files(), ids.id_count()), (4, 4));
        assert_eq!(ids.id(2), 2);
        assert_eq!(ids.file(3), Some(3));
        assert_eq!(ids.file(4), None);
    }

    #[test]
    fn removed_ids_are_freed_and_reused_lowest_first() {
        let ids = BuildingIds::identity(6);
        // Remove files 1 and 3.
        let after = ids.follow(&[0, 2, 4, 5]);
        assert!(!after.is_identity());
        assert_eq!(after.files(), 4);
        assert_eq!(
            (0..4).map(|j| after.id(j)).collect::<Vec<_>>(),
            [0, 2, 4, 5]
        );
        assert_eq!(after.file(1), None);
        assert_eq!(after.file(3), None);
        assert_eq!(after.file(4), Some(2));
        // Add three files: ids 1 and 3 come back, then 6.
        let more = after.follow(&[0, FREE, 1, 2, FREE, 3, FREE]);
        assert_eq!(
            (0..7).map(|j| more.id(j)).collect::<Vec<_>>(),
            [0, 1, 2, 4, 3, 5, 6]
        );
        for id in 0..7 {
            assert_eq!(more.id(more.file(id).unwrap()), id);
        }
    }

    #[test]
    fn trailing_free_ids_are_dropped() {
        let ids = BuildingIds::identity(3).follow(&[0]);
        assert_eq!(ids.id_count(), 1);
        let again = ids.follow(&[0, FREE]);
        assert_eq!(again.id(1), 1);
        assert_eq!(again, BuildingIds::identity(2));
    }

    #[test]
    fn the_same_changes_give_the_same_ids() {
        let run = || {
            let mut ids = BuildingIds::identity(10);
            ids = ids.follow(&[9, 0, 1, 2, 4, 5, 6, 7]);
            ids = ids.follow(&[FREE, 0, 1, FREE, 2, 3, 4, 5, 6, 7]);
            ids
        };
        assert_eq!(run(), run());
    }

    #[test]
    #[should_panic(expected = "kept twice")]
    fn an_old_file_cannot_be_kept_twice() {
        let _ = BuildingIds::identity(2).follow(&[0, 0]);
    }
}
