//! Identity rules: which id each file, container and symbol of a new listing
//! gets, given what the index knew before (SDD 5.1, 4.3 rule for change 5,
//! 21).
//!
//! Ids are assigned once and then kept. Plots, notes, tours and bookmarks
//! point at them, so these rules are what keeps the map's geography stable
//! across renames (design rule 2).
//!
//! Every function here is pure and deterministic: the output depends only
//! on the input values, never on their order, on thread timing or on hash
//! map order (SDD 23.1). Inputs are sorted by path bytes before any rule
//! runs, and only ordered maps are iterated.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::{NodeId, NodeKind, RepoPath, SymbolKind};

/// The BLAKE3 hash of empty content. Empty files are never paired by
/// content (rule 3 of [`assign_files`]): every empty file has this hash.
pub const EMPTY_CONTENT_HASH: [u8; 32] = [
    0xaf, 0x13, 0x49, 0xb9, 0xf5, 0xf9, 0xa1, 0xa6, 0xa0, 0x40, 0x4d, 0xea, 0x36, 0xdc, 0xc9, 0x49,
    0x9b, 0xcb, 0x25, 0xc9, 0xad, 0xc1, 0x12, 0xb7, 0xcc, 0x9a, 0x93, 0xca, 0xe4, 0x1f, 0x32, 0x62,
];

/// A file the index already has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub id: NodeId,
    pub path: RepoPath,
    /// BLAKE3 of the file's content, if it was read.
    pub content_hash: Option<[u8; 32]>,
}

/// A file in the new listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub path: RepoPath,
    /// BLAKE3 of the file's content, if it was read.
    pub content_hash: Option<[u8; 32]>,
}

/// A rename reported by git.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rename {
    pub from: RepoPath,
    pub to: RepoPath,
}

/// Why an id moved to a new path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MoveReason {
    /// Git reported the rename.
    GitRename,
    /// The file vanished and reappeared with the same content hash.
    SameContent,
    /// A container: every file it held moved with it to the new path.
    Contents,
}

/// An id that now lives at another path. Each becomes an `alias` row
/// (`old_path`, `node`) in the store (SDD 18.4).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moved {
    pub id: NodeId,
    pub from: RepoPath,
    pub to: RepoPath,
    pub why: MoveReason,
}

/// The result of [`assign_files`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FileAssignment {
    /// The id of each seen file, parallel to `seen`.
    pub ids: Vec<NodeId>,
    /// Indexes into `seen` of the files that got a new id, ascending.
    pub added: Vec<u32>,
    /// Ids that moved to a new path, sorted by new path, then old path.
    pub moved: Vec<Moved>,
    /// Ids of known files that are gone, in path order.
    pub removed: Vec<NodeId>,
}

/// Ids already given out in one assignment, plus the caller's view of the
/// store. Hands out derived ids, salted when the plain one is taken.
struct Taken<'a> {
    local: BTreeSet<NodeId>,
    in_use: &'a dyn Fn(NodeId) -> bool,
}

impl Taken<'_> {
    fn is_taken(&self, id: NodeId) -> bool {
        self.local.contains(&id) || (self.in_use)(id)
    }

    /// `NodeId::derive`, or `derive_salted` with salt 1, 2, ... until the id
    /// is free. The id is then taken.
    ///
    /// Panics if every salt is taken, which only an `in_use` that always
    /// answers yes can cause.
    fn fresh(&mut self, path: &RepoPath, name: &str, kind: NodeKind) -> NodeId {
        let mut id = NodeId::derive(path, name, kind);
        let mut salt: u32 = 0;
        while self.is_taken(id) {
            salt = salt
                .checked_add(1)
                .expect("identity: every salted id is in use");
            id = NodeId::derive_salted(path, name, kind, salt);
        }
        self.local.insert(id);
        id
    }
}

/// Decides the id of every seen file.
///
/// The rules run in this order, over inputs sorted by path bytes:
///
/// 1. A seen path equal to a known path keeps that id.
/// 2. For each git rename (in `(from, to)` order) whose `from` is known and
///    no longer seen and whose `to` is seen and not yet matched, the id
///    moves. A path already used by an earlier rename is not used again.
/// 3. Among the known files still unmatched ("vanished") and the seen files
///    still unmatched ("new"), files are grouped by content hash. A group
///    with exactly one vanished and exactly one new file moves the id. A
///    group with more than one file on either side is ambiguous and nothing
///    in it is paired: two vanished files with one new file of the same
///    hash all go to rules 4 and 5. Files without a hash and empty files
///    ([`EMPTY_CONTENT_HASH`]) are never paired. Only vanished files take
///    part, so a copy of a file that still exists gets a new id.
/// 4. Every remaining new file, in path order, gets
///    `NodeId::derive(path, "", File)`. If that id is taken (held by any
///    known file, given out earlier in this call, or `in_use` says so), the
///    first free `derive_salted` with salt 1, 2, ... is used. A rename
///    `a -> b` followed later by a new file at `a` is such a case.
/// 5. Every remaining vanished file is removed.
///
/// `in_use` answers whether an id belongs to some node outside this call
/// (a container, a symbol, a node in another table). It is asked only while
/// picking new ids. Paths and ids in `known`, and paths in `seen`, are
/// expected to be unique. If they are not, the result is still
/// deterministic: a repeated seen path gets one id for every copy, the
/// first known entry of a repeated path (in id order) is the one matched,
/// an id is never given to two paths, and an id that some seen path still
/// holds is never listed as removed.
pub fn assign_files(
    known: &[Known],
    seen: &[Seen],
    renames: &[Rename],
    in_use: &dyn Fn(NodeId) -> bool,
) -> FileAssignment {
    // Known files in (path, id) order; the first of any repeated path is
    // the one matched by path.
    let mut korder: Vec<usize> = (0..known.len()).collect();
    korder.sort_by(|&a, &b| (&known[a].path, known[a].id).cmp(&(&known[b].path, known[b].id)));
    let mut known_by_path: BTreeMap<&RepoPath, usize> = BTreeMap::new();
    for &k in &korder {
        known_by_path.entry(&known[k].path).or_insert(k);
    }
    let mut matched = vec![false; known.len()];

    // Seen paths, unique; a repeated path takes the smallest hash.
    let mut seen_hash: BTreeMap<&RepoPath, Option<[u8; 32]>> = BTreeMap::new();
    for s in seen {
        seen_hash
            .entry(&s.path)
            .and_modify(|h| *h = (*h).min(s.content_hash))
            .or_insert(s.content_hash);
    }
    let mut assigned: BTreeMap<&RepoPath, NodeId> = BTreeMap::new();
    // Ids held by a seen path; guards against repeated ids in `known`.
    let mut live: BTreeSet<NodeId> = BTreeSet::new();
    let mut moved = Vec::new();

    // Rule 1: same path.
    for &path in seen_hash.keys() {
        if let Some(&k) = known_by_path.get(path)
            && live.insert(known[k].id)
        {
            assigned.insert(path, known[k].id);
            matched[k] = true;
        }
    }

    // Rule 2: git renames.
    let mut renames: Vec<&Rename> = renames.iter().collect();
    renames.sort();
    renames.dedup();
    for r in renames {
        if seen_hash.contains_key(&r.from) || !seen_hash.contains_key(&r.to) {
            continue;
        }
        if assigned.contains_key(&r.to) {
            continue;
        }
        let Some(&k) = known_by_path.get(&r.from) else {
            continue;
        };
        if matched[k] || !live.insert(known[k].id) {
            continue;
        }
        matched[k] = true;
        let (to, _) = seen_hash.get_key_value(&r.to).expect("checked above");
        assigned.insert(to, known[k].id);
        moved.push(Moved {
            id: known[k].id,
            from: known[k].path.clone(),
            to: r.to.clone(),
            why: MoveReason::GitRename,
        });
    }

    // Rule 3: unique content match between vanished and new files.
    let pairable = |h: Option<[u8; 32]>| h.filter(|h| *h != EMPTY_CONTENT_HASH);
    let mut groups: BTreeMap<[u8; 32], (Vec<usize>, Vec<&RepoPath>)> = BTreeMap::new();
    for &k in &korder {
        if !matched[k]
            && !live.contains(&known[k].id)
            && let Some(h) = pairable(known[k].content_hash)
        {
            groups.entry(h).or_default().0.push(k);
        }
    }
    for (&path, &h) in &seen_hash {
        if !assigned.contains_key(path)
            && let Some(h) = pairable(h)
        {
            groups.entry(h).or_default().1.push(path);
        }
    }
    for (vanished, new) in groups.values() {
        if let ([k], [path]) = (vanished.as_slice(), new.as_slice())
            && live.insert(known[*k].id)
        {
            matched[*k] = true;
            assigned.insert(path, known[*k].id);
            moved.push(Moved {
                id: known[*k].id,
                from: known[*k].path.clone(),
                to: (*path).clone(),
                why: MoveReason::SameContent,
            });
        }
    }

    // Rule 4: fresh ids in path order.
    let mut taken = Taken {
        local: known.iter().map(|k| k.id).collect(),
        in_use,
    };
    let mut fresh_paths: BTreeSet<&RepoPath> = BTreeSet::new();
    for &path in seen_hash.keys() {
        if !assigned.contains_key(path) {
            let id = taken.fresh(path, "", NodeKind::File);
            assigned.insert(path, id);
            fresh_paths.insert(path);
        }
    }

    // Rule 5: the rest is removed.
    let removed = removed_ids(
        korder
            .iter()
            .filter(|&&k| !matched[k])
            .map(|&k| known[k].id),
        &live,
    );

    let ids = seen.iter().map(|s| assigned[&s.path]).collect();
    let added = (0..seen.len())
        .filter(|&i| fresh_paths.contains(&seen[i].path))
        .map(index_u32)
        .collect();
    moved.sort_by(|a, b| (&a.to, &a.from, a.id).cmp(&(&b.to, &b.from, b.id)));
    FileAssignment {
        ids,
        added,
        moved,
        removed,
    }
}

/// A unit or module the index already has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownContainer {
    pub id: NodeId,
    pub path: RepoPath,
    /// [`NodeKind::Unit`] or [`NodeKind::Module`].
    pub kind: NodeKind,
}

/// A unit or module in the new listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenContainer {
    pub path: RepoPath,
    /// [`NodeKind::Unit`] or [`NodeKind::Module`].
    pub kind: NodeKind,
}

/// The result of [`assign_containers`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ContainerAssignment {
    /// The id of each seen container, parallel to `seen`.
    pub ids: Vec<NodeId>,
    /// Indexes into `seen` of the containers that got a new id, ascending.
    pub added: Vec<u32>,
    /// Ids that moved to a new path ([`MoveReason::Contents`]), sorted by
    /// new path, then old path.
    pub moved: Vec<Moved>,
    /// Ids of known containers that are gone, in (path, kind) order.
    pub removed: Vec<NodeId>,
}

/// Decides the id of every seen unit and module. Containers are matched by
/// path and kind together.
///
/// 1. A seen container with the path and kind of a known one keeps its id.
/// 2. A known container other than the root whose path is no longer seen
///    (as any kind) takes its id to a new path when every known file below
///    it, at any depth, moved (`files.moved`, rules 2 and 3 of [`assign_files`]) and all of
///    them now sit at the same place below one new path: the file's path
///    relative to the container is unchanged. The new path must be seen
///    with the same kind and not yet matched. If two known containers lead
///    to the same new container, neither moves. A container that held no
///    files does not move. If a unit and a module at one old path could
///    both move, only the unit does, so each old path gives one alias row.
/// 3. Every remaining seen container, in (path, kind) order, gets
///    `NodeId::derive(path, "", kind)`, salted as in [`assign_files`] when
///    taken. Ids of known containers, known files and the files in `files`
///    count as taken.
/// 4. Every remaining known container is removed.
///
/// `known_files` is the `known` passed to [`assign_files`] and `files` its
/// result.
pub fn assign_containers(
    known: &[KnownContainer],
    seen: &[SeenContainer],
    known_files: &[Known],
    files: &FileAssignment,
    in_use: &dyn Fn(NodeId) -> bool,
) -> ContainerAssignment {
    type Key<'a> = (&'a RepoPath, NodeKind);

    let mut korder: Vec<usize> = (0..known.len()).collect();
    korder.sort_by(|&a, &b| {
        (&known[a].path, known[a].kind, known[a].id).cmp(&(
            &known[b].path,
            known[b].kind,
            known[b].id,
        ))
    });
    let mut known_by_key: BTreeMap<Key, usize> = BTreeMap::new();
    for &k in &korder {
        known_by_key
            .entry((&known[k].path, known[k].kind))
            .or_insert(k);
    }
    let mut matched = vec![false; known.len()];

    let seen_keys: BTreeSet<Key> = seen.iter().map(|s| (&s.path, s.kind)).collect();
    let seen_paths: BTreeSet<&RepoPath> = seen.iter().map(|s| &s.path).collect();
    let mut assigned: BTreeMap<Key, NodeId> = BTreeMap::new();
    let mut live: BTreeSet<NodeId> = BTreeSet::new();

    // Rule 1: same path and kind.
    for &key in &seen_keys {
        if let Some(&k) = known_by_key.get(&key)
            && live.insert(known[k].id)
        {
            assigned.insert(key, known[k].id);
            matched[k] = true;
        }
    }

    // Rule 2: every file moved to the same place below one new path.
    let file_moves: BTreeMap<&RepoPath, &RepoPath> =
        files.moved.iter().map(|m| (&m.from, &m.to)).collect();
    let mut kfiles: Vec<&RepoPath> = known_files.iter().map(|f| &f.path).collect();
    kfiles.sort();
    kfiles.dedup();
    let mut claims: BTreeMap<(RepoPath, NodeKind), Vec<usize>> = BTreeMap::new();
    for &k in &korder {
        let c = &known[k];
        if matched[k] || c.path.is_root() || seen_paths.contains(&c.path) {
            continue;
        }
        if let Some(target) = moved_container_path(&c.path, &kfiles, &file_moves) {
            claims.entry((target, c.kind)).or_default().push(k);
        }
    }
    // Unambiguous claims on a free target, in (old path, kind) order. Only
    // the first per old path moves (a unit before a module), so every old
    // path gives at most one alias row.
    let mut wins: Vec<(usize, Key)> = Vec::new();
    for ((target, kind), ks) in &claims {
        if let [k] = ks.as_slice()
            && let Some(&key) = seen_keys.get(&(target, *kind))
            && !assigned.contains_key(&key)
        {
            wins.push((*k, key));
        }
    }
    wins.sort_by(|a, b| {
        (&known[a.0].path, known[a.0].kind).cmp(&(&known[b.0].path, known[b.0].kind))
    });
    let mut moved: Vec<Moved> = Vec::new();
    for (k, key) in wins {
        if moved.last().is_some_and(|m| m.from == known[k].path) || !live.insert(known[k].id) {
            continue;
        }
        matched[k] = true;
        assigned.insert(key, known[k].id);
        moved.push(Moved {
            id: known[k].id,
            from: known[k].path.clone(),
            to: key.0.clone(),
            why: MoveReason::Contents,
        });
    }

    // Rule 3: fresh ids in (path, kind) order.
    let mut taken = Taken {
        local: known
            .iter()
            .map(|c| c.id)
            .chain(known_files.iter().map(|f| f.id))
            .chain(files.ids.iter().copied())
            .collect(),
        in_use,
    };
    let mut fresh: BTreeSet<Key> = BTreeSet::new();
    for &key in &seen_keys {
        if let Entry::Vacant(slot) = assigned.entry(key) {
            slot.insert(taken.fresh(key.0, "", key.1));
            fresh.insert(key);
        }
    }

    // Rule 4: the rest is removed.
    let removed = removed_ids(
        korder
            .iter()
            .filter(|&&k| !matched[k])
            .map(|&k| known[k].id),
        &live,
    );

    let ids = seen.iter().map(|s| assigned[&(&s.path, s.kind)]).collect();
    let added = (0..seen.len())
        .filter(|&i| fresh.contains(&(&seen[i].path, seen[i].kind)))
        .map(index_u32)
        .collect();
    moved.sort_by(|a, b| (&a.to, &a.from, a.id).cmp(&(&b.to, &b.from, b.id)));
    ContainerAssignment {
        ids,
        added,
        moved,
        removed,
    }
}

/// The one new path every known file below `dir` moved under, keeping its
/// path relative to `dir`; `None` if there are no such files, one did not
/// move, or they disagree. `kfiles` is sorted; `dir` is not the root.
fn moved_container_path(
    dir: &RepoPath,
    kfiles: &[&RepoPath],
    moves: &BTreeMap<&RepoPath, &RepoPath>,
) -> Option<RepoPath> {
    // Paths below `dir` all start with `dir/`, so in byte order they form
    // one run of the sorted list.
    let mut prefix = dir.as_bytes().to_vec();
    prefix.push(b'/');
    let start = kfiles.partition_point(|f| f.as_bytes() < prefix.as_slice());
    let below = kfiles[start..]
        .iter()
        .take_while(|f| f.as_bytes().starts_with(&prefix));
    let mut target: Option<RepoPath> = None;
    for f in below {
        let to = moves.get(f)?;
        let rel = &f.as_bytes()[prefix.len()..];
        let to = to.as_bytes();
        if !to.ends_with(rel) {
            return None;
        }
        let head = &to[..to.len() - rel.len()];
        let base = match head {
            [] => RepoPath::root(),
            [rest @ .., b'/'] => RepoPath::from_bytes(rest.to_vec()).ok()?,
            _ => return None,
        };
        match &target {
            None => target = Some(base),
            Some(t) if *t == base => {}
            Some(_) => return None,
        }
    }
    target
}

/// What identifies a symbol inside its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SymbolKey<'a> {
    pub qualified: &'a str,
    pub kind: SymbolKind,
    /// Numbers the symbols with the same qualified name and kind inside one
    /// file in source order, from 0. Overloads, redefinitions and `cfg`
    /// twins are told apart by it. See [`symbol_ordinals`].
    pub ordinal: u16,
}

/// The ordinal of each symbol, given a file's symbols in source order as
/// (qualified name, kind). Past 65,535 repeats the ordinal stays at the
/// maximum.
pub fn symbol_ordinals<'a>(symbols: impl IntoIterator<Item = (&'a str, SymbolKind)>) -> Vec<u16> {
    let mut next: BTreeMap<(&str, SymbolKind), u16> = BTreeMap::new();
    symbols
        .into_iter()
        .map(|key| {
            let n = next.entry(key).or_insert(0);
            let ord = *n;
            *n = n.saturating_add(1);
            ord
        })
        .collect()
}

/// The result of [`assign_symbols`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SymbolAssignment {
    /// The id of each parsed symbol, parallel to `parsed`.
    pub ids: Vec<NodeId>,
    /// Indexes into `parsed` of the symbols that got a new id, ascending.
    pub added: Vec<u32>,
    /// Ids of known symbols that are gone, in key order.
    pub removed: Vec<NodeId>,
}

/// Decides the id of every symbol parsed from one file.
///
/// 1. A parsed key equal to a known key keeps its id.
/// 2. Every other key, in key order, gets
///    `NodeId::derive(file_path, name, Symbol)` where `name` is the
///    qualified name, followed by `#` and the ordinal when the ordinal is
///    not 0. When taken (by `file`, a known symbol, an id given out earlier
///    in this call, or `in_use`), it is salted as in [`assign_files`]. Two
///    symbols that differ only in [`SymbolKind`] derive the same id, so the
///    second in key order is salted.
/// 3. Every known key not parsed is removed.
///
/// There is no rename detection for symbols. `file_path` is the file's
/// current path, so after a file rename its new symbols derive from the new
/// path while its kept symbols keep their ids.
pub fn assign_symbols(
    file: NodeId,
    file_path: &RepoPath,
    known: &[(NodeId, SymbolKey<'_>)],
    parsed: &[SymbolKey<'_>],
    in_use: &dyn Fn(NodeId) -> bool,
) -> SymbolAssignment {
    let mut korder: Vec<usize> = (0..known.len()).collect();
    korder.sort_by(|&a, &b| (known[a].1, known[a].0).cmp(&(known[b].1, known[b].0)));
    let mut known_by_key: BTreeMap<SymbolKey, usize> = BTreeMap::new();
    for &k in &korder {
        known_by_key.entry(known[k].1).or_insert(k);
    }
    let mut matched = vec![false; known.len()];

    let keys: BTreeSet<SymbolKey> = parsed.iter().copied().collect();
    let mut assigned: BTreeMap<SymbolKey, NodeId> = BTreeMap::new();
    for &key in &keys {
        if let Some(&k) = known_by_key.get(&key) {
            assigned.insert(key, known[k].0);
            matched[k] = true;
        }
    }

    let mut taken = Taken {
        local: known.iter().map(|k| k.0).chain([file]).collect(),
        in_use,
    };
    let mut fresh: BTreeSet<SymbolKey> = BTreeSet::new();
    for &key in &keys {
        if let Entry::Vacant(slot) = assigned.entry(key) {
            let name = if key.ordinal == 0 {
                key.qualified.to_owned()
            } else {
                format!("{}#{}", key.qualified, key.ordinal)
            };
            slot.insert(taken.fresh(file_path, &name, NodeKind::Symbol));
            fresh.insert(key);
        }
    }

    let live: BTreeSet<NodeId> = assigned.values().copied().collect();
    let removed = removed_ids(
        korder.iter().filter(|&&k| !matched[k]).map(|&k| known[k].0),
        &live,
    );
    let ids = parsed.iter().map(|k| assigned[k]).collect();
    let added = (0..parsed.len())
        .filter(|&i| fresh.contains(&parsed[i]))
        .map(index_u32)
        .collect();
    SymbolAssignment {
        ids,
        added,
        removed,
    }
}

/// The ids of unmatched known entries, in their order, without repeats and
/// without any id still held by a seen node.
fn removed_ids(unmatched: impl Iterator<Item = NodeId>, live: &BTreeSet<NodeId>) -> Vec<NodeId> {
    let mut out_set = BTreeSet::new();
    unmatched
        .filter(|id| !live.contains(id) && out_set.insert(*id))
        .collect()
}

/// An index into an input slice as stored in the outputs. Inputs longer
/// than `u32::MAX` are not supported.
fn index_u32(i: usize) -> u32 {
    u32::try_from(i).expect("identity: more than u32::MAX inputs")
}

#[cfg(test)]
mod tests;
