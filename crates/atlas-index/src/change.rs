//! The change record an incremental update publishes (story #82): small,
//! made of ids, for the layout's rules for change (SDD 4.3) and the scene.

use atlas_core::{NodeId, RepoPath};

/// A node that kept its id at a new path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub id: NodeId,
    pub from: RepoPath,
    pub to: RepoPath,
}

/// What one update changed in the stored graph. Every list is sorted and
/// holds each id once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphChange {
    /// Files and containers (units, modules) that are new.
    pub added: Vec<NodeId>,
    /// Files and containers that are gone, with their symbols.
    pub removed: Vec<NodeId>,
    /// Files and containers whose row changed and that are not in `added`
    /// (content hash, flags, parent, path, name).
    pub updated: Vec<NodeId>,
    /// Ids kept at a new path, sorted by id. Each is in `updated` too.
    pub moved: Vec<Moved>,
    /// Files whose symbol rows changed (a symbol added, removed, renamed or
    /// moved in the file, or the file's path changed).
    pub symbols_changed: Vec<NodeId>,
    /// Files whose `Loc` changed: id, old and new value.
    pub size_changed: Vec<(NodeId, u32, u32)>,
}

impl GraphChange {
    /// True when nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.updated.is_empty()
            && self.moved.is_empty()
            && self.symbols_changed.is_empty()
            && self.size_changed.is_empty()
    }

    /// Whether `id` is named anywhere in this change.
    pub fn names(&self, id: NodeId) -> bool {
        self.added.contains(&id)
            || self.removed.contains(&id)
            || self.updated.contains(&id)
            || self.symbols_changed.contains(&id)
            || self.size_changed.iter().any(|s| s.0 == id)
    }

    pub(crate) fn normalise(&mut self) {
        for v in [
            &mut self.added,
            &mut self.removed,
            &mut self.updated,
            &mut self.symbols_changed,
        ] {
            v.sort_unstable();
            v.dedup();
        }
        self.moved.sort_by_key(|m| m.id);
        self.size_changed.sort_unstable_by_key(|s| s.0);
    }
}
