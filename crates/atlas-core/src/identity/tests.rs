use std::collections::BTreeMap;

use super::*;

fn p(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn h(n: u8) -> Option<[u8; 32]> {
    Some([n; 32])
}

fn d(path: &str) -> NodeId {
    NodeId::derive(&p(path), "", NodeKind::File)
}

fn salted(path: &str, salt: u32) -> NodeId {
    NodeId::derive_salted(&p(path), "", NodeKind::File, salt)
}

fn free(_: NodeId) -> bool {
    false
}

fn known(path: &str, hash: Option<[u8; 32]>) -> Known {
    Known {
        id: d(path),
        path: p(path),
        content_hash: hash,
    }
}

fn known_id(id: NodeId, path: &str, hash: Option<[u8; 32]>) -> Known {
    Known {
        id,
        path: p(path),
        content_hash: hash,
    }
}

fn seen(path: &str, hash: Option<[u8; 32]>) -> Seen {
    Seen {
        path: p(path),
        content_hash: hash,
    }
}

fn rename(from: &str, to: &str) -> Rename {
    Rename {
        from: p(from),
        to: p(to),
    }
}

fn moved(id: NodeId, from: &str, to: &str, why: MoveReason) -> Moved {
    Moved {
        id,
        from: p(from),
        to: p(to),
        why,
    }
}

#[test]
fn empty_content_hash_matches_the_blake3_empty_vector() {
    // Pinned to the published BLAKE3 test vector for empty input (checked
    // once against the `blake3` crate 1.8.9, which this crate does not
    // depend on). Guards the constant against edits.
    let hex: String = EMPTY_CONTENT_HASH
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        hex,
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
}

// ---- Files: one table test per rule ----

#[test]
fn rule1_same_path_keeps_id() {
    let odd = NodeId(7);
    let k = [known_id(odd, "a.rs", h(1)), known("b.rs", h(2))];
    let s = [seen("b.rs", h(9)), seen("a.rs", h(1))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("b.rs"), odd]);
    assert!(out.added.is_empty() && out.moved.is_empty() && out.removed.is_empty());
}

#[test]
fn rule2_git_rename_moves_id() {
    let k = [known("old.rs", h(1))];
    let s = [seen("new.rs", h(2))];
    let out = assign_files(&k, &s, &[rename("old.rs", "new.rs")], &free);
    assert_eq!(out.ids, vec![d("old.rs")]);
    assert_eq!(
        out.moved,
        vec![moved(
            d("old.rs"),
            "old.rs",
            "new.rs",
            MoveReason::GitRename
        )]
    );
    assert!(out.added.is_empty() && out.removed.is_empty());
}

#[test]
fn rule2_skips_rename_whose_source_is_still_seen_or_target_taken() {
    // `from` still exists: a copy, not a rename.
    let k = [known("a.rs", h(1))];
    let s = [seen("a.rs", h(1)), seen("b.rs", h(1))];
    let out = assign_files(&k, &s, &[rename("a.rs", "b.rs")], &free);
    assert_eq!(out.ids, vec![d("a.rs"), d("b.rs")]);
    assert_eq!(out.added, vec![1]);
    assert!(out.moved.is_empty());

    // `to` already kept its own id by rule 1.
    let k = [known("a.rs", h(1)), known("b.rs", h(2))];
    let s = [seen("b.rs", h(2))];
    let out = assign_files(&k, &s, &[rename("a.rs", "b.rs")], &free);
    assert_eq!(out.ids, vec![d("b.rs")]);
    assert_eq!(out.removed, vec![d("a.rs")]);
    assert!(out.moved.is_empty());

    // `from` unknown, `to` unseen: ignored.
    let out = assign_files(
        &[],
        &[seen("x", h(1))],
        &[rename("q", "x"), rename("x", "z")],
        &free,
    );
    assert_eq!(out.ids, vec![d("x")]);
    assert_eq!(out.added, vec![0]);
}

#[test]
fn rule2_two_renames_of_one_file_use_the_first_in_order() {
    let k = [known("a", h(1))];
    let s = [seen("c", h(5)), seen("b", h(6))];
    let r = [rename("a", "c"), rename("a", "b")];
    let out = assign_files(&k, &s, &r, &free);
    assert_eq!(out.ids, vec![d("c"), d("a")]);
    assert_eq!(out.added, vec![0]);
}

#[test]
fn rule3_same_content_under_new_path_moves_id() {
    let k = [known("src/x.rs", h(3)), known("keep.rs", h(4))];
    let s = [seen("keep.rs", h(4)), seen("lib/x.rs", h(3))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("keep.rs"), d("src/x.rs")]);
    assert_eq!(
        out.moved,
        vec![moved(
            d("src/x.rs"),
            "src/x.rs",
            "lib/x.rs",
            MoveReason::SameContent
        )]
    );
    assert!(out.added.is_empty() && out.removed.is_empty());
}

#[test]
fn rule3_two_vanished_one_new_with_same_hash_pairs_nothing() {
    let k = [known("a", h(1)), known("b", h(1))];
    let s = [seen("c", h(1))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("c")]);
    assert_eq!(out.added, vec![0]);
    assert!(out.moved.is_empty());
    assert_eq!(out.removed, vec![d("a"), d("b")]);
}

#[test]
fn rule3_one_vanished_two_new_with_same_hash_pairs_nothing() {
    let k = [known("a", h(1))];
    let s = [seen("b", h(1)), seen("c", h(1))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("b"), d("c")]);
    assert_eq!(out.removed, vec![d("a")]);
    assert!(out.moved.is_empty());
}

#[test]
fn rule3_copy_of_an_existing_file_gets_a_new_id() {
    // Same hash as a file that is still there (a copy or an in-repo
    // symlink): only vanished files take part.
    let k = [known("a", h(1)), known("gone", h(2))];
    let s = [seen("a", h(1)), seen("copy", h(1))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("a"), d("copy")]);
    assert_eq!(out.removed, vec![d("gone")]);
}

#[test]
fn rule3_never_pairs_empty_or_unhashed_files() {
    let empty = Some(EMPTY_CONTENT_HASH);
    let k = [known("e1", empty), known("n1", None)];
    let s = [seen("e2", empty), seen("n2", None)];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("e2"), d("n2")]);
    assert_eq!(out.added, vec![0, 1]);
    assert!(out.moved.is_empty());
    assert_eq!(out.removed, vec![d("e1"), d("n1")]);
}

#[test]
fn case_only_rename_keeps_id_by_git_or_by_content() {
    let k = [known("Readme.md", h(8))];
    let s = [seen("README.md", h(9))];
    let out = assign_files(&k, &s, &[rename("Readme.md", "README.md")], &free);
    assert_eq!(out.ids, vec![d("Readme.md")]);
    assert_eq!(out.moved[0].why, MoveReason::GitRename);

    let s = [seen("README.md", h(8))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![d("Readme.md")]);
    assert_eq!(out.moved[0].why, MoveReason::SameContent);
}

#[test]
fn rule4_new_file_at_a_renamed_away_path_is_salted() {
    // First run: a -> b by git.
    let k = [known("a", h(1))];
    let first = assign_files(&k, &[seen("b", h(1))], &[rename("a", "b")], &free);
    assert_eq!(first.ids, vec![d("a")]);

    // Later: a new file appears at `a`; derive("a") is held by `b`.
    let k = [known_id(d("a"), "b", h(1))];
    let s = [seen("a", h(2)), seen("b", h(1))];
    let out = assign_files(&k, &s, &[], &free);
    assert_eq!(out.ids, vec![salted("a", 1), d("a")]);
    assert_eq!(out.added, vec![0]);
}

#[test]
fn rule4_forced_collision_resolves_to_the_same_salted_id_every_run() {
    let blocked = [d("x"), salted("x", 1)];
    let in_use = |id: NodeId| blocked.contains(&id);
    let s = [seen("x", h(1))];
    let a = assign_files(&[], &s, &[], &in_use);
    let b = assign_files(&[], &s, &[], &in_use);
    assert_eq!(a.ids, vec![salted("x", 2)]);
    assert_eq!(a, b);
}

#[test]
fn rule4_salting_does_not_depend_on_input_order() {
    let blocked = [d("a"), d("b")];
    let in_use = |id: NodeId| blocked.contains(&id);
    let s1 = [seen("a", None), seen("b", None)];
    let s2 = [seen("b", None), seen("a", None)];
    let o1 = assign_files(&[], &s1, &[], &in_use);
    let o2 = assign_files(&[], &s2, &[], &in_use);
    assert_eq!(o1.ids, vec![salted("a", 1), salted("b", 1)]);
    assert_eq!(o2.ids, vec![salted("b", 1), salted("a", 1)]);
}

#[test]
fn rule5_vanished_files_are_removed_in_path_order() {
    let k = [known("z", h(1)), known("a", None), known("m", h(2))];
    let out = assign_files(&k, &[], &[], &free);
    assert_eq!(out.removed, vec![d("a"), d("m"), d("z")]);
    assert!(out.ids.is_empty());
}

#[test]
fn files_are_deterministic() {
    let k = [
        known("src/a.rs", h(1)),
        known("src/b.rs", h(2)),
        known("old/c.rs", h(3)),
    ];
    let s = [
        seen("src/a.rs", h(1)),
        seen("src/b2.rs", h(4)),
        seen("new/c.rs", h(3)),
        seen("fresh.rs", h(5)),
    ];
    let r = [rename("src/b.rs", "src/b2.rs")];
    let first = assign_files(&k, &s, &r, &free);
    for _ in 0..10 {
        assert_eq!(assign_files(&k, &s, &r, &free), first);
    }
    assert_eq!(
        first.ids,
        vec![d("src/a.rs"), d("src/b.rs"), d("old/c.rs"), d("fresh.rs")]
    );
    assert_eq!(first.added, vec![3]);
    assert_eq!(
        first.moved,
        vec![
            moved(
                d("old/c.rs"),
                "old/c.rs",
                "new/c.rs",
                MoveReason::SameContent
            ),
            moved(
                d("src/b.rs"),
                "src/b.rs",
                "src/b2.rs",
                MoveReason::GitRename
            ),
        ]
    );
}

#[test]
fn repeated_known_paths_or_ids_never_remove_or_share_a_live_id() {
    let x = NodeId(5);
    let k = [known_id(x, "a", h(1)), known_id(x, "a", h(1))];
    let out = assign_files(&k, &[seen("a", h(1))], &[], &free);
    assert_eq!(out.ids, vec![x]);
    assert!(out.removed.is_empty());

    // One id on two known paths: it goes to one seen path only.
    let k = [known_id(x, "a", h(1)), known_id(x, "b", h(2))];
    let s = [seen("a", h(1)), seen("c", h(2))];
    let out = assign_files(&k, &s, &[rename("b", "c")], &free);
    assert_eq!(out.ids, vec![x, d("c")]);
    assert!(out.moved.is_empty() && out.removed.is_empty());
}

// ---- Containers ----

fn kc(path: &str, kind: NodeKind) -> KnownContainer {
    KnownContainer {
        id: NodeId::derive(&p(path), "", kind),
        path: p(path),
        kind,
    }
}

fn sc(path: &str, kind: NodeKind) -> SeenContainer {
    SeenContainer {
        path: p(path),
        kind,
    }
}

fn cid(path: &str, kind: NodeKind) -> NodeId {
    NodeId::derive(&p(path), "", kind)
}

const M: NodeKind = NodeKind::Module;
const U: NodeKind = NodeKind::Unit;

#[test]
fn container_same_path_and_kind_keeps_id() {
    let k = [kc("", U), kc("src", M)];
    let s = [sc("src", M), sc("", U), sc("lib", M)];
    let files = FileAssignment::default();
    let out = assign_containers(&k, &s, &[], &files, &free);
    assert_eq!(out.ids, vec![cid("src", M), cid("", U), cid("lib", M)]);
    assert_eq!(out.added, vec![2]);
    assert!(out.removed.is_empty() && out.moved.is_empty());
}

#[test]
fn container_whose_folder_was_renamed_keeps_id() {
    let kf = [
        known("old/a.rs", h(1)),
        known("old/sub/b.rs", h(2)),
        known("top.rs", h(3)),
    ];
    let sf = [
        seen("new/a.rs", h(1)),
        seen("new/sub/b.rs", h(9)),
        seen("top.rs", h(3)),
    ];
    let files = assign_files(&kf, &sf, &[rename("old/sub/b.rs", "new/sub/b.rs")], &free);
    assert_eq!(files.moved.len(), 2);
    let k = [kc("", U), kc("old", M), kc("old/sub", M)];
    let s = [sc("", U), sc("new", M), sc("new/sub", M)];
    let out = assign_containers(&k, &s, &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("", U), cid("old", M), cid("old/sub", M)]);
    assert_eq!(
        out.moved,
        vec![
            moved(cid("old", M), "old", "new", MoveReason::Contents),
            moved(
                cid("old/sub", M),
                "old/sub",
                "new/sub",
                MoveReason::Contents
            ),
        ]
    );
    assert!(out.added.is_empty() && out.removed.is_empty());
}

#[test]
fn container_holding_only_subfolders_follows_them() {
    let kf = [known("p/q/a", h(1))];
    let files = assign_files(&kf, &[seen("r/q/a", h(1))], &[], &free);
    let k = [kc("p", M), kc("p/q", M)];
    let s = [sc("r", M), sc("r/q", M)];
    let out = assign_containers(&k, &s, &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("p", M), cid("p/q", M)]);
}

#[test]
fn container_does_not_move_when_a_file_stayed_behind_or_split() {
    // One file removed, not moved.
    let kf = [known("old/a", h(1)), known("old/b", None)];
    let files = assign_files(&kf, &[seen("new/a", h(1))], &[], &free);
    let k = [kc("old", M)];
    let s = [sc("new", M)];
    let out = assign_containers(&k, &s, &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("new", M)]);
    assert_eq!(out.removed, vec![cid("old", M)]);

    // Files split over two new folders.
    let kf = [known("old/a", h(1)), known("old/b", h(2))];
    let files = assign_files(&kf, &[seen("x/a", h(1)), seen("y/b", h(2))], &[], &free);
    let s = [sc("x", M), sc("y", M)];
    let out = assign_containers(&k, &s, &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("x", M), cid("y", M)]);
    assert!(out.moved.is_empty());

    // File renamed inside the move: relative path changed.
    let kf = [known("old/a", h(1))];
    let files = assign_files(&kf, &[seen("new/b", h(1))], &[], &free);
    let out = assign_containers(&k, &[sc("new", M)], &kf, &files, &free);
    assert!(out.moved.is_empty());
}

#[test]
fn container_without_files_or_with_other_kind_does_not_move() {
    let files = FileAssignment::default();
    let out = assign_containers(&[kc("old", M)], &[sc("new", M)], &[], &files, &free);
    assert_eq!(out.ids, vec![cid("new", M)]);
    assert_eq!(out.removed, vec![cid("old", M)]);

    let kf = [known("old/a", h(1))];
    let files = assign_files(&kf, &[seen("new/a", h(1))], &[], &free);
    let out = assign_containers(&[kc("old", U)], &[sc("new", M)], &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("new", M)]);
    assert!(out.moved.is_empty());
}

#[test]
fn two_containers_claiming_one_target_neither_moves() {
    // `a/x` and `b/x` both moved under `c`, keeping their relative path
    // from their own folders: `a` and `b` both lead to `c`.
    let kf = [known("a/x", h(1)), known("b/y", h(2))];
    let files = assign_files(&kf, &[seen("c/x", h(1)), seen("c/y", h(2))], &[], &free);
    let k = [kc("a", M), kc("b", M)];
    let out = assign_containers(&k, &[sc("c", M)], &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("c", M)]);
    assert_eq!(out.removed, vec![cid("a", M), cid("b", M)]);
}

#[test]
fn unit_and_module_at_one_old_path_give_one_alias() {
    let kf = [known("pkg/a", h(1))];
    let files = assign_files(&kf, &[seen("lib/pkg/a", h(1))], &[], &free);
    let k = [kc("pkg", M), kc("pkg", U)];
    let s = [sc("lib/pkg", M), sc("lib/pkg", U)];
    let out = assign_containers(&k, &s, &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("lib/pkg", M), cid("pkg", U)]);
    assert_eq!(
        out.moved,
        vec![moved(cid("pkg", U), "pkg", "lib/pkg", MoveReason::Contents)]
    );
    assert_eq!(out.removed, vec![cid("pkg", M)]);
}

#[test]
fn root_container_never_moves() {
    let kf = [known("a", h(1))];
    let files = assign_files(&kf, &[seen("pkg/a", h(1))], &[], &free);
    let out = assign_containers(&[kc("", U)], &[sc("pkg", U)], &kf, &files, &free);
    assert_eq!(out.ids, vec![cid("pkg", U)]);
    assert_eq!(out.removed, vec![cid("", U)]);
}

#[test]
fn container_ids_avoid_file_ids_and_in_use() {
    let blocked = [cid("m", M)];
    let in_use = |id: NodeId| blocked.contains(&id);
    let files = FileAssignment::default();
    let out = assign_containers(&[], &[sc("m", M)], &[], &files, &in_use);
    assert_eq!(out.ids, vec![NodeId::derive_salted(&p("m"), "", M, 1)]);
}

// ---- Symbols ----

fn key(q: &str, kind: SymbolKind, ordinal: u16) -> SymbolKey<'_> {
    SymbolKey {
        qualified: q,
        kind,
        ordinal,
    }
}

fn sid(path: &str, name: &str) -> NodeId {
    NodeId::derive(&p(path), name, NodeKind::Symbol)
}

const F: SymbolKind = SymbolKind::Function;

#[test]
fn symbol_ordinals_count_per_name_and_kind() {
    let ords = symbol_ordinals([
        ("f", F),
        ("g", F),
        ("f", F),
        ("f", SymbolKind::Struct),
        ("f", F),
    ]);
    assert_eq!(ords, vec![0, 0, 1, 0, 2]);
}

#[test]
fn symbols_keep_add_and_remove() {
    let file = d("lib.rs");
    let path = p("lib.rs");
    let old = NodeId(42);
    let known = [(old, key("a::f", F, 0)), (NodeId(43), key("gone", F, 0))];
    let parsed = [key("a::g", F, 0), key("a::f", F, 0), key("a::g", F, 1)];
    let out = assign_symbols(file, &path, &known, &parsed, &free);
    assert_eq!(
        out.ids,
        vec![sid("lib.rs", "a::g"), old, sid("lib.rs", "a::g#1")]
    );
    assert_eq!(out.added, vec![0, 2]);
    assert_eq!(out.removed, vec![NodeId(43)]);
}

#[test]
fn symbols_differing_only_in_kind_are_salted_in_key_order() {
    let path = p("x.rs");
    let parsed = [key("T", SymbolKind::Struct, 0), key("T", F, 0)];
    let out = assign_symbols(d("x.rs"), &path, &[], &parsed, &free);
    // Function (0) sorts before Struct (3).
    let salted1 = NodeId::derive_salted(&path, "T", NodeKind::Symbol, 1);
    assert_eq!(out.ids, vec![salted1, sid("x.rs", "T")]);
}

#[test]
fn symbol_ids_avoid_the_file_id() {
    let path = p("x.rs");
    let clash = sid("x.rs", "f");
    let out = assign_symbols(clash, &path, &[], &[key("f", F, 0)], &free);
    assert_eq!(
        out.ids,
        vec![NodeId::derive_salted(&path, "f", NodeKind::Symbol, 1)]
    );
}

// ---- Property tests ----

/// xorshift64*, fixed seed; enough for shuffles and small scenarios.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

const DIRS: [&str; 5] = ["", "src", "src/a", "lib", "Lib"];
const NAMES: [&str; 7] = ["a.rs", "b.rs", "Readme.md", "README.md", "x", "y", "z.py"];

fn random_path(rng: &mut Rng) -> RepoPath {
    let dir = DIRS[rng.below(DIRS.len())];
    let name = NAMES[rng.below(NAMES.len())];
    if dir.is_empty() {
        p(name)
    } else {
        p(&format!("{dir}/{name}"))
    }
}

fn random_hash(rng: &mut Rng) -> Option<[u8; 32]> {
    match rng.below(7) {
        0 => None,
        1 => Some(EMPTY_CONTENT_HASH),
        n => h(n as u8),
    }
}

struct Scenario {
    known: Vec<Known>,
    seen: Vec<Seen>,
    renames: Vec<Rename>,
    blocked: Vec<NodeId>,
}

fn scenario(rng: &mut Rng) -> Scenario {
    let mut known: Vec<Known> = Vec::new();
    for _ in 0..rng.below(14) {
        let path = random_path(rng);
        if known.iter().any(|k| k.path == path) {
            continue;
        }
        let id = if rng.chance(20) {
            NodeId(rng.next())
        } else {
            NodeId::derive(&path, "", NodeKind::File)
        };
        let content_hash = random_hash(rng);
        known.push(Known {
            id,
            path,
            content_hash,
        });
    }
    let mut seen: Vec<Seen> = Vec::new();
    let mut renames = Vec::new();
    let push = |seen: &mut Vec<Seen>, s: Seen| {
        if !seen.iter().any(|x| x.path == s.path) {
            seen.push(s);
        }
    };
    for k in &known {
        match rng.below(6) {
            0 => {} // deleted
            1 => {
                let to = random_path(rng);
                if rng.chance(50) {
                    renames.push(Rename {
                        from: k.path.clone(),
                        to: to.clone(),
                    });
                }
                let content_hash = if rng.chance(70) {
                    k.content_hash
                } else {
                    random_hash(rng)
                };
                push(
                    &mut seen,
                    Seen {
                        path: to,
                        content_hash,
                    },
                );
            }
            2 => {
                // copy
                push(
                    &mut seen,
                    Seen {
                        path: k.path.clone(),
                        content_hash: k.content_hash,
                    },
                );
                let to = random_path(rng);
                push(
                    &mut seen,
                    Seen {
                        path: to,
                        content_hash: k.content_hash,
                    },
                );
            }
            3 => push(
                &mut seen,
                Seen {
                    path: k.path.clone(),
                    content_hash: random_hash(rng),
                },
            ),
            _ => push(
                &mut seen,
                Seen {
                    path: k.path.clone(),
                    content_hash: k.content_hash,
                },
            ),
        }
    }
    for _ in 0..rng.below(5) {
        let path = random_path(rng);
        let content_hash = random_hash(rng);
        push(&mut seen, Seen { path, content_hash });
    }
    for _ in 0..rng.below(3) {
        renames.push(Rename {
            from: random_path(rng),
            to: random_path(rng),
        });
    }
    let mut blocked = Vec::new();
    for _ in 0..rng.below(3) {
        let path = random_path(rng);
        blocked.push(NodeId::derive(&path, "", NodeKind::File));
        if rng.chance(30) {
            blocked.push(NodeId::derive_salted(&path, "", NodeKind::File, 1));
        }
    }
    Scenario {
        known,
        seen,
        renames,
        blocked,
    }
}

/// The output with input positions replaced by paths.
#[derive(Debug, PartialEq, Eq)]
struct Normal {
    ids: BTreeMap<RepoPath, NodeId>,
    added: Vec<RepoPath>,
    moved: Vec<Moved>,
    removed: Vec<NodeId>,
}

fn normal(seen: &[Seen], out: &FileAssignment) -> Normal {
    let mut added: Vec<RepoPath> = out
        .added
        .iter()
        .map(|&i| seen[i as usize].path.clone())
        .collect();
    added.sort();
    Normal {
        ids: seen
            .iter()
            .zip(&out.ids)
            .map(|(s, &id)| (s.path.clone(), id))
            .collect(),
        added,
        moved: out.moved.clone(),
        removed: out.removed.clone(),
    }
}

const CASES: usize = 1_000;

#[test]
fn property_shuffled_input_gives_the_same_output() {
    let mut rng = Rng(0x00a7_1a50_0061_0001);
    for _ in 0..CASES {
        let mut sc = scenario(&mut rng);
        let blocked = sc.blocked.clone();
        let in_use = |id: NodeId| blocked.contains(&id);
        let base = normal(
            &sc.seen,
            &assign_files(&sc.known, &sc.seen, &sc.renames, &in_use),
        );
        for _ in 0..3 {
            rng.shuffle(&mut sc.known);
            rng.shuffle(&mut sc.seen);
            rng.shuffle(&mut sc.renames);
            let out = assign_files(&sc.known, &sc.seen, &sc.renames, &in_use);
            assert_eq!(normal(&sc.seen, &out), base);
        }
    }
}

#[test]
fn property_assignment_is_idempotent_and_ids_are_unique() {
    let mut rng = Rng(0x00a7_1a50_0061_0002);
    for _ in 0..CASES {
        let sc = scenario(&mut rng);
        let in_use = |id: NodeId| sc.blocked.contains(&id);
        let first = assign_files(&sc.known, &sc.seen, &sc.renames, &in_use);

        // Every seen file has its own id, and none of the new ones is
        // blocked or held by a known file.
        let mut ids = first.ids.clone();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), sc.seen.len());
        for &i in &first.added {
            let id = first.ids[i as usize];
            assert!(!sc.blocked.contains(&id));
            assert!(!sc.known.iter().any(|k| k.id == id));
        }
        // Every known file is kept, moved or removed, exactly once.
        assert_eq!(
            sc.seen.len() - first.added.len() + first.removed.len(),
            sc.known.len()
        );

        let again: Vec<Known> = sc
            .seen
            .iter()
            .zip(&first.ids)
            .map(|(s, &id)| Known {
                id,
                path: s.path.clone(),
                content_hash: s.content_hash,
            })
            .collect();
        let second = assign_files(&again, &sc.seen, &sc.renames, &in_use);
        assert_eq!(second.ids, first.ids);
        assert!(second.added.is_empty());
        assert!(second.moved.is_empty());
        assert!(second.removed.is_empty());
    }
}

/// Every folder holding a file, as modules, plus the root as a unit.
fn containers_of<'a>(paths: impl Iterator<Item = &'a RepoPath>) -> Vec<SeenContainer> {
    let mut dirs: Vec<RepoPath> = Vec::new();
    for path in paths {
        let mut cur = path.parent();
        while let Some(dir) = cur {
            if dir.is_root() {
                break;
            }
            cur = dir.parent();
            dirs.push(dir);
        }
    }
    dirs.sort();
    dirs.dedup();
    let mut out: Vec<SeenContainer> = dirs
        .into_iter()
        .map(|path| SeenContainer { path, kind: M })
        .collect();
    out.push(SeenContainer {
        path: RepoPath::root(),
        kind: U,
    });
    out
}

#[test]
fn property_containers_ignore_input_order_and_are_idempotent() {
    let mut rng = Rng(0x00a7_1a50_0061_0003);
    for _ in 0..CASES {
        let mut sc = scenario(&mut rng);
        let files = assign_files(&sc.known, &sc.seen, &sc.renames, &free);
        let mut kcs: Vec<KnownContainer> = containers_of(sc.known.iter().map(|k| &k.path))
            .into_iter()
            .map(|c| KnownContainer {
                id: if rng.chance(20) {
                    NodeId(rng.next())
                } else {
                    NodeId::derive(&c.path, "", c.kind)
                },
                path: c.path,
                kind: c.kind,
            })
            .collect();
        let mut scs = containers_of(sc.seen.iter().map(|s| &s.path));
        let base = assign_containers(&kcs, &scs, &sc.known, &files, &free);
        let by_key = |scs: &[SeenContainer], out: &ContainerAssignment| {
            let ids: BTreeMap<(RepoPath, NodeKind), NodeId> = scs
                .iter()
                .zip(&out.ids)
                .map(|(c, &id)| ((c.path.clone(), c.kind), id))
                .collect();
            let mut added: Vec<RepoPath> = out
                .added
                .iter()
                .map(|&i| scs[i as usize].path.clone())
                .collect();
            added.sort();
            (ids, added, out.moved.clone(), out.removed.clone())
        };
        let expect = by_key(&scs, &base);

        // Shuffle containers and files (the file assignment is
        // recomputed for the shuffled files, as a caller would).
        rng.shuffle(&mut kcs);
        rng.shuffle(&mut scs);
        rng.shuffle(&mut sc.known);
        rng.shuffle(&mut sc.seen);
        let files2 = assign_files(&sc.known, &sc.seen, &sc.renames, &free);
        let out = assign_containers(&kcs, &scs, &sc.known, &files2, &free);
        assert_eq!(by_key(&scs, &out), expect);

        // Idempotent: the result as the known set changes nothing.
        let known2: Vec<KnownContainer> = scs
            .iter()
            .zip(&out.ids)
            .map(|(c, &id)| KnownContainer {
                id,
                path: c.path.clone(),
                kind: c.kind,
            })
            .collect();
        let again = assign_containers(&known2, &scs, &sc.known, &files2, &free);
        assert_eq!(again.ids, out.ids);
        assert!(again.added.is_empty() && again.moved.is_empty() && again.removed.is_empty());
    }
}

fn as_map<'a>(parsed: &[SymbolKey<'a>], out: &SymbolAssignment) -> BTreeMap<SymbolKey<'a>, NodeId> {
    parsed
        .iter()
        .copied()
        .zip(out.ids.iter().copied())
        .collect()
}

#[test]
fn property_symbols_ignore_input_order_and_are_idempotent() {
    const QS: [&str; 4] = ["f", "g", "m::f", "T"];
    let kinds = [F, SymbolKind::Struct, SymbolKind::Method];
    let mut rng = Rng(0x00a7_1a50_0061_0004);
    let path = p("src/lib.rs");
    let file = d("src/lib.rs");
    for _ in 0..CASES {
        let mut known: Vec<(NodeId, SymbolKey)> = Vec::new();
        for _ in 0..rng.below(8) {
            let k = key(QS[rng.below(4)], kinds[rng.below(3)], rng.below(3) as u16);
            if !known.iter().any(|(_, x)| *x == k) {
                known.push((NodeId(rng.next() % 64), k));
            }
        }
        let mut parsed: Vec<SymbolKey> = (0..rng.below(8))
            .map(|_| key(QS[rng.below(4)], kinds[rng.below(3)], rng.below(3) as u16))
            .collect();
        parsed.sort();
        parsed.dedup();
        let base = assign_symbols(file, &path, &known, &parsed, &free);
        let expect = as_map(&parsed, &base);
        rng.shuffle(&mut known);
        rng.shuffle(&mut parsed);
        let out = assign_symbols(file, &path, &known, &parsed, &free);
        assert_eq!(as_map(&parsed, &out), expect);
        assert_eq!(out.removed, base.removed);

        let known2: Vec<(NodeId, SymbolKey)> = out
            .ids
            .iter()
            .copied()
            .zip(parsed.iter().copied())
            .collect();
        let again = assign_symbols(file, &path, &known2, &parsed, &free);
        assert_eq!(again.ids, out.ids);
        assert!(again.added.is_empty() && again.removed.is_empty());
    }
}
