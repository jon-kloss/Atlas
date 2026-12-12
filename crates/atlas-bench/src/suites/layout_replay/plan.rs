//! Turns two container trees from `atlas_layout::plan_tree` (before and
//! after one commit) into the change batch for `Replay::step`.
//!
//! - A file in the old tree only: [`Change::Remove`].
//! - A container in the new tree only, whose parent is in both: one
//!   [`Change::AddContainer`] with everything below it. Files already placed
//!   elsewhere move into it.
//! - A file in both whose container or path changed (and that no new
//!   container takes in): [`Change::Rename`]; whose measure changed:
//!   [`Change::Measure`].
//! - A file in the new tree only, in a container of both: [`Change::Add`].
//! - A container in the old tree only empties and goes on its own.
//!
//! A file whose container changes while its folder does not is a plan move:
//! the district plan changed (a unit appeared or went, SDD 4.1), not the
//! file. The engine counts it as a move to another directory like any other
//! change of container; the suite reports plan moves on their own.
//!
//! A container in both trees under different parents cannot be expressed as
//! a change: [`diff`] returns [`Restructure`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use atlas_core::NodeId;
use atlas_layout::{Change, ContainerIn, FileIn};

/// The change batch of one commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub batch: Vec<Change>,
    /// Files whose container changed while their folder did not, sorted.
    pub plan_moves: Vec<NodeId>,
    /// Containers added.
    pub containers_added: usize,
}

/// A container that would have to change parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Restructure {
    pub container: NodeId,
    pub path: Vec<u8>,
}

impl fmt::Display for Restructure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the district plan moved container {:?} ({}) under another parent; \
             the rules for change cannot express that",
            self.container,
            String::from_utf8_lossy(&self.path)
        )
    }
}

impl std::error::Error for Restructure {}

struct Flat<'a> {
    /// Container -> (parent, node).
    conts: BTreeMap<NodeId, (Option<NodeId>, &'a ContainerIn)>,
    /// File -> (container, file).
    files: BTreeMap<NodeId, (NodeId, &'a FileIn)>,
}

fn flatten(root: &ContainerIn) -> Flat<'_> {
    let mut f = Flat {
        conts: BTreeMap::new(),
        files: BTreeMap::new(),
    };
    let mut stack = vec![(None, root)];
    while let Some((parent, c)) = stack.pop() {
        f.conts.insert(c.id, (parent, c));
        for file in &c.files {
            f.files.insert(file.id, (c.id, file));
        }
        stack.extend(c.children.iter().map(|k| (Some(c.id), k)));
    }
    f
}

fn dir_of(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[][..], |i| &path[..i])
}

/// The batch that turns `old` into `new`. The two roots must have the same
/// id (the city).
pub fn diff(old: &ContainerIn, new: &ContainerIn) -> Result<Diff, Restructure> {
    assert_eq!(old.id, new.id, "the city keeps its id");
    let o = flatten(old);
    let n = flatten(new);
    let mut d = Diff::default();

    for (&id, &(parent, c)) in &n.conts {
        if let Some(&(old_parent, _)) = o.conts.get(&id)
            && old_parent != parent
        {
            return Err(Restructure {
                container: id,
                path: c.path.clone(),
            });
        }
    }

    // Maximal new containers, and every file inside them.
    let mut taken_in: BTreeSet<NodeId> = BTreeSet::new();
    for (&id, &(parent, c)) in &n.conts {
        let Some(parent) = parent else { continue };
        if o.conts.contains_key(&id) || !o.conts.contains_key(&parent) {
            continue;
        }
        // Every container below a new one must be new too (checked above:
        // an old one would have changed parent).
        let mut stack = vec![c];
        while let Some(s) = stack.pop() {
            d.containers_added += 1;
            taken_in.extend(s.files.iter().map(|f| f.id));
            stack.extend(&s.children);
        }
        d.batch.push(Change::AddContainer(c.clone(), parent));
    }

    for &id in o.files.keys() {
        if !n.files.contains_key(&id) {
            d.batch.push(Change::Remove(id));
        }
    }

    for (&id, &(parent, f)) in &n.files {
        match o.files.get(&id) {
            None => {
                if !taken_in.contains(&id) {
                    d.batch.push(Change::Add(f.clone(), parent));
                }
            }
            Some(&(old_parent, of)) => {
                if old_parent != parent && dir_of(&of.path) == dir_of(&f.path) {
                    d.plan_moves.push(id);
                }
                if taken_in.contains(&id) {
                    continue;
                }
                if old_parent != parent || of.path != f.path {
                    d.batch.push(Change::Rename {
                        id,
                        new_path: f.path.clone(),
                        new_parent: parent,
                    });
                }
                if of.measure != f.measure {
                    d.batch.push(Change::Measure(id, f.measure));
                }
            }
        }
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_layout::{ContainerKind, Measure, Role};

    fn file(id: u64, path: &str, lines: u32) -> FileIn {
        FileIn {
            id: NodeId(id),
            measure: Measure::Lines(lines),
            first_commit: 0,
            path: path.as_bytes().to_vec(),
        }
    }

    fn cont(id: u64, kind: ContainerKind, path: &str) -> ContainerIn {
        ContainerIn {
            id: NodeId(id),
            kind,
            role: Role::Library,
            pinned_order: None,
            first_commit: 0,
            path: path.as_bytes().to_vec(),
            children: Vec::new(),
            files: Vec::new(),
        }
    }

    fn city(mods: Vec<ContainerIn>) -> ContainerIn {
        let mut d = cont(2, ContainerKind::District, "src");
        d.children = mods;
        let mut c = cont(1, ContainerKind::City, "");
        c.children = vec![d];
        c
    }

    #[test]
    fn every_kind_of_change() {
        let mut a = cont(10, ContainerKind::Module, "src/a");
        a.files = vec![file(100, "src/a/x.rs", 10), file(101, "src/a/y.rs", 10)];
        let mut b = cont(11, ContainerKind::Module, "src/b");
        b.files = vec![file(102, "src/b/z.rs", 10), file(103, "src/b/w.rs", 10)];
        let old = city(vec![a, b]);

        // x renamed in place and grown, y removed, z moved to a new module c
        // with a new file, w moved to a, a new file in b.
        let mut a2 = cont(10, ContainerKind::Module, "src/a");
        a2.files = vec![file(100, "src/a/x2.rs", 90), file(103, "src/a/w.rs", 10)];
        let mut b2 = cont(11, ContainerKind::Module, "src/b");
        b2.files = vec![file(104, "src/b/new.rs", 5)];
        let mut c2 = cont(12, ContainerKind::Module, "src/c");
        c2.files = vec![file(102, "src/c/z.rs", 10), file(105, "src/c/n.rs", 1)];
        let new = city(vec![a2, b2, c2.clone()]);

        let d = diff(&old, &new).unwrap();
        assert_eq!(d.containers_added, 1);
        assert!(d.plan_moves.is_empty());
        let mut want = vec![
            Change::AddContainer(c2, NodeId(2)),
            Change::Remove(NodeId(101)),
            Change::Rename {
                id: NodeId(100),
                new_path: b"src/a/x2.rs".to_vec(),
                new_parent: NodeId(10),
            },
            Change::Measure(NodeId(100), Measure::Lines(90)),
            Change::Rename {
                id: NodeId(103),
                new_path: b"src/a/w.rs".to_vec(),
                new_parent: NodeId(10),
            },
            Change::Add(file(104, "src/b/new.rs", 5), NodeId(11)),
        ];
        let mut got = d.batch.clone();
        let key = |c: &Change| format!("{c:?}");
        want.sort_by_key(key);
        got.sort_by_key(key);
        assert_eq!(got, want);
    }

    #[test]
    fn a_new_container_over_files_that_stay_put_is_a_plan_move() {
        let mut a = cont(10, ContainerKind::Module, "src/a");
        a.files = vec![file(100, "src/a/x.rs", 10)];
        let old = city(vec![a]);
        // Same file, same folder, now in a container with another id (a unit
        // appeared at src/a).
        let mut u = cont(20, ContainerKind::Module, "src/a");
        u.files = vec![file(100, "src/a/x.rs", 10)];
        let new = city(vec![u]);
        let d = diff(&old, &new).unwrap();
        assert_eq!(d.plan_moves, vec![NodeId(100)]);
        assert_eq!(d.batch.len(), 1);
    }

    #[test]
    fn a_container_that_changes_parent_is_refused() {
        let mut a = cont(10, ContainerKind::Module, "src/a");
        a.files = vec![file(100, "src/a/x.rs", 10)];
        let old = city(vec![a.clone()]);
        let mut d2 = cont(3, ContainerKind::District, "other");
        d2.children = vec![a];
        let mut new = cont(1, ContainerKind::City, "");
        let mut keep = cont(2, ContainerKind::District, "src");
        keep.files = vec![file(101, "src/k.rs", 1)];
        new.children = vec![keep, d2];
        let e = diff(&old, &new).unwrap_err();
        assert_eq!(e.container, NodeId(10));
    }

    #[test]
    fn same_trees_give_an_empty_batch() {
        let mut a = cont(10, ContainerKind::Module, "src/a");
        a.files = vec![file(100, "src/a/x.rs", 10)];
        let t = city(vec![a]);
        assert_eq!(diff(&t, &t).unwrap(), Diff::default());
    }
}
