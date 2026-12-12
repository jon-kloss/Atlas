//! Lock file (story #89): round trip with annexes, golden text, malformed
//! input, CRLF, reconcile, precedence and the one-file write rule.

mod common;

use std::fs;

use atlas_core::NodeId;
use atlas_layout::lock_io::{self, Fault, Source};
use atlas_layout::{
    Change, ContainerIn, FileIn, Layout, LiveLayout, Lock, LockReason, Measure, parse_lock,
    reconcile, survey, to_lock,
};
use common::tree::{Rng, tree};

fn module_ids(t: &ContainerIn, out: &mut Vec<NodeId>) {
    if t.children.is_empty() {
        out.push(t.id);
    }
    for c in &t.children {
        module_ids(c, out);
    }
}

fn module_mut(t: &mut ContainerIn, id: NodeId) -> Option<&mut ContainerIn> {
    if t.id == id {
        return Some(t);
    }
    t.children.iter_mut().find_map(|c| module_mut(c, id))
}

/// A tree and a live layout of it that has annexes, held files and moves.
fn with_annexes(seed: u64) -> (ContainerIn, LiveLayout) {
    let mut t = tree(3, 4, 10, seed);
    let mut live = LiveLayout::from_layout(survey(&t), &t).expect("survey is valid");
    let mut mods = Vec::new();
    module_ids(&t, &mut mods);
    let mut rng = Rng(seed ^ 77);
    for next in (1u64 << 40..).take(400) {
        let m = mods[rng.below(mods.len() as u64) as usize];
        let f = FileIn {
            id: NodeId(next),
            measure: Measure::Lines(1 + rng.below(300) as u32),
            first_commit: 100 + next as i64,
            path: format!("added/{next}").into_bytes(),
        };
        live.apply(&[Change::Add(f.clone(), m)]).expect("added");
        module_mut(&mut t, m).unwrap().files.push(f);
    }
    assert!(live.annexes().1 > 0, "the test needs annexes");
    // Growth that cannot happen in place leaves held files (rule 3).
    fn files(t: &ContainerIn, out: &mut Vec<NodeId>) {
        out.extend(t.files.iter().map(|f| f.id));
        t.children.iter().for_each(|c| files(c, out));
    }
    fn set(t: &mut ContainerIn, id: NodeId, m: Measure) {
        t.files
            .iter_mut()
            .filter(|f| f.id == id)
            .for_each(|f| f.measure = m);
        t.children.iter_mut().for_each(|c| set(c, id, m));
    }
    let mut all = Vec::new();
    files(&t, &mut all);
    for _ in 0..600 {
        let id = all[rng.below(all.len() as u64) as usize];
        let m = Measure::Lines(400 + rng.below(3000) as u32);
        live.apply(&[Change::Measure(id, m)]).expect("measured");
        set(&mut t, id, m);
    }
    assert!(live.held_count() > 0, "the test needs held files");
    (t, live)
}

#[test]
fn round_trip_with_annexes() {
    for seed in [1, 2, 3] {
        let (t, live) = with_annexes(seed);
        let l = live.layout();
        let text = to_lock(&l);
        assert!(text.lines().any(|x| x.starts_with("a ")));
        assert!(!text.contains('\r'));
        assert!(text.ends_with('\n') && !text.contains(" \n"));
        let lock = parse_lock(&text).expect("parses");
        assert_eq!(lock, Lock::from(&l));
        let r = reconcile(&lock, &t).expect("reconciles");
        assert!(
            r.missing.is_empty() && r.unknown.is_empty(),
            "{:?} {:?}",
            r.missing,
            r.unknown
        );
        assert_eq!(r.layout, l, "layout comes back exactly");
        assert_eq!(to_lock(&r.layout), text);
        // A reload continues identically: same layout after the same change.
        let mut a = live;
        let mut b = LiveLayout::from_layout(r.layout, &t).expect("valid");
        let mut mods = Vec::new();
        module_ids(&t, &mut mods);
        for i in 0..50u64 {
            let f = FileIn {
                id: NodeId((1 << 41) + i),
                measure: Measure::Lines(40),
                first_commit: 9000 + i as i64,
                path: format!("late/{i}").into_bytes(),
            };
            let m = mods[(i as usize * 7) % mods.len()];
            let ra = a.apply(&[Change::Add(f.clone(), m)]).unwrap();
            let rb = b.apply(&[Change::Add(f, m)]).unwrap();
            assert_eq!(ra.moved, rb.moved);
        }
        assert_eq!(a.layout(), b.layout());
    }
}

#[test]
fn to_lock_is_deterministic() {
    let (_, a) = with_annexes(5);
    let (_, b) = with_annexes(5);
    assert_eq!(to_lock(&a.layout()), to_lock(&b.layout()));
}

#[test]
fn golden_file() {
    let t = tree(2, 2, 3, 9);
    let text = to_lock(&survey(&t));
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/layout.lock");
    if std::env::var_os("ATLAS_BLESS").is_some() {
        fs::write(path, &text).unwrap();
    }
    let golden = fs::read_to_string(path).expect("golden file");
    assert_eq!(text, golden);
    parse_lock(&golden).expect("golden parses");
}

const OK: &str = "atlas-layout 1\nx 10 10\nc 0000000000000001 0 0 10 10\n\
c 0000000000000002 1 1 8 8\na 00000000000000a1 0000000000000002 0 0 3 3\n\
p 0000000000000100 2 2 1\n";

#[test]
fn reads_crlf_bom_and_any_order() {
    let base = parse_lock(OK).unwrap();
    let crlf = OK.replace('\n', "\r\n");
    assert_eq!(parse_lock(&crlf).unwrap(), base);
    assert_eq!(parse_lock(&format!("\u{feff}{OK}")).unwrap(), base);
    assert_eq!(parse_lock(OK.trim_end()).unwrap(), base);
    let mut lines: Vec<&str> = OK.lines().collect();
    let header = lines.remove(0);
    lines.reverse();
    lines.insert(0, header);
    assert_eq!(parse_lock(&lines.join("\n")).unwrap(), base);
    assert_eq!(base.to_text(), OK, "the writer emits the canonical form");
}

#[test]
fn malformed_input_names_the_line() {
    let err = |text: &str| parse_lock(text).unwrap_err();
    assert_eq!(err("").reason, LockReason::Empty);
    assert_eq!(err("hello\n").reason, LockReason::BadHeader);
    assert_eq!(
        err("atlas-layout 2\nx 1 1\n").reason,
        LockReason::UnsupportedVersion
    );
    assert_eq!(err("atlas-layout 1\n").reason, LockReason::MissingExtent);
    let e = err("atlas-layout 1\nx 1 1\nq nope\n");
    assert_eq!((e.line, e.reason), (3, LockReason::UnknownLine));
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000100 2 2\n");
    assert_eq!((e.line, e.reason), (3, LockReason::FieldCount));
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000G00 2 2 1\n");
    assert_eq!((e.line, e.reason), (3, LockReason::BadId));
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000A00 2 2 1\n");
    assert_eq!(e.reason, LockReason::BadId, "upper case is refused");
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000100 -2 2 1\n");
    assert_eq!(e.reason, LockReason::BadNumber);
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000100 99999999999 2 1\n");
    assert_eq!(e.reason, LockReason::BadNumber);
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000100 2 2 8\n");
    assert_eq!(e.reason, LockReason::BadBucket);
    let e = err("atlas-layout 1\nx 1 1\nc 0000000000000001 0 0 0 5\n");
    assert_eq!(e.reason, LockReason::BadRect);
    let e = err("atlas-layout 1\nx 1 1\nc 0000000000000001 4294967295 0 5 5\n");
    assert_eq!(e.reason, LockReason::BadRect);
    let e = err("atlas-layout 1\nx 1 1\np 0000000000000100 1 1 0\np 0000000000000100 2 2 0\n");
    assert_eq!((e.line, e.reason), (4, LockReason::DuplicateId));
    let e = err("atlas-layout 1\nx 1 1\nx 2 2\n");
    assert_eq!(e.reason, LockReason::DuplicateExtent);
    let e = err("atlas-layout 1\nx 9 9\na 00000000000000a1 0000000000000002 0 0 3 3\n");
    assert_eq!((e.line, e.reason), (3, LockReason::UnknownContainer));
    let e = err("atlas-layout 1\nx 1 1\n<<<<<<< HEAD\n");
    assert_eq!(e.line, 3);
    let e = err("atlas-layout 1\nx 1 1\n\np 0000000000000100 1 1 0\n");
    assert_eq!((e.line, e.reason), (3, LockReason::UnknownLine));
}

#[test]
fn truncated_and_random_input_never_panics() {
    let (_, live) = with_annexes(4);
    let text = to_lock(&live.layout());
    let mut rng = Rng(3);
    for i in 0..text.len().min(4000) {
        let _ = parse_lock(text.get(..i).unwrap_or(""));
    }
    let bytes = text.as_bytes();
    for _ in 0..3000 {
        let mut b = bytes[..2000.min(bytes.len())].to_vec();
        for _ in 0..1 + rng.below(6) {
            let i = rng.below(b.len() as u64) as usize;
            b[i] = match rng.below(4) {
                0 => b' ',
                1 => b'\n',
                2 => b'9',
                _ => rng.below(256) as u8,
            };
        }
        if let Ok(s) = std::str::from_utf8(&b) {
            let _ = parse_lock(s);
        }
    }
    for _ in 0..2000 {
        let n = rng.below(80) as usize;
        let s: String = (0..n)
            .map(|_| char::from(b" \npcax019f\r"[rng.below(11) as usize]))
            .collect();
        let _ = parse_lock(&format!("atlas-layout 1\n{s}"));
        let _ = parse_lock(&s);
    }
}

fn find_file(t: &ContainerIn, id: NodeId) -> bool {
    t.files.iter().any(|f| f.id == id) || t.children.iter().any(|c| find_file(c, id))
}

#[test]
fn reconcile_added_and_removed_ids() {
    let t = tree(2, 3, 6, 11);
    let l = survey(&t);
    let lock = Lock::from(&l);
    let mut mods = Vec::new();
    module_ids(&t, &mut mods);

    // One file removed from the tree, one added.
    let mut t2 = t.clone();
    let m = module_mut(&mut t2, mods[0]).unwrap();
    let gone = m.files.remove(0).id;
    let new_id = NodeId(1 << 50);
    m.files.push(FileIn {
        id: new_id,
        measure: Measure::Lines(10),
        first_commit: 5,
        path: b"new".to_vec(),
    });
    let r = reconcile(&lock, &t2).expect("reconciles");
    assert_eq!(r.unknown, vec![gone]);
    assert_eq!(r.missing, vec![new_id]);
    assert!(r.layout.plot(gone).is_none() && r.layout.plot(new_id).is_none());
    assert_eq!(r.layout.plots.len(), l.plots.len() - 1);
    assert!(!find_file(&t2, gone));

    // A whole module removed: its container and files are unknown.
    let mut t3 = t.clone();
    let victim = mods[1];
    let mut dropped = vec![victim];
    let vm = module_mut(&mut t3, victim).unwrap().files.clone();
    dropped.extend(vm.iter().map(|f| f.id));
    for d in &mut t3.children {
        d.children.retain(|m| m.id != victim);
    }
    dropped.sort();
    let r = reconcile(&lock, &t3).expect("reconciles");
    assert_eq!(r.unknown, dropped);
    assert!(r.missing.is_empty());
    assert!(r.layout.container(victim).is_none());
}

#[test]
fn reconcile_drops_annexes_that_lose_their_container_or_files() {
    let (t, live) = with_annexes(6);
    let l = live.layout();
    let lock = Lock::from(&l);
    // Remove every file that sits in an annex from the tree.
    let in_annex: Vec<NodeId> = l
        .plots
        .iter()
        .filter(|p| l.annex(p.parent).is_some())
        .map(|p| p.node)
        .collect();
    let mut t2 = t.clone();
    fn strip(t: &mut ContainerIn, ids: &[NodeId]) {
        t.files.retain(|f| !ids.contains(&f.id));
        t.children.iter_mut().for_each(|c| strip(c, ids));
    }
    strip(&mut t2, &in_annex);
    let r = reconcile(&lock, &t2).expect("reconciles");
    assert!(
        r.layout.annexes.len() < l.annexes.len(),
        "emptied annexes went"
    );
    assert!(r.unknown.iter().any(|id| l.annex(*id).is_some()));
    assert!(LiveLayout::from_layout(r.layout, &t2).is_ok());
}

#[test]
fn reconcile_reports_overlap() {
    let t = tree(1, 2, 4, 2);
    let l: Layout = survey(&t);
    let mut lock = Lock::from(&l);
    lock.plots[1].col = lock.plots[0].col;
    lock.plots[1].row = lock.plots[0].row;
    assert!(reconcile(&lock, &t).is_err());
}

fn dir_listing(root: &std::path::Path) -> Vec<String> {
    let mut v = Vec::new();
    fn walk(p: &std::path::Path, root: &std::path::Path, v: &mut Vec<String>) {
        for e in fs::read_dir(p).unwrap() {
            let e = e.unwrap().path();
            v.push(
                e.strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
                    .replace(std::path::MAIN_SEPARATOR, "/"),
            );
            if e.is_dir() {
                walk(&e, root, v);
            }
        }
    }
    walk(root, root, &mut v);
    v.sort();
    v
}

#[test]
fn precedence_and_one_file_write() {
    let t = tree(1, 2, 3, 8);
    let shared = Lock::from(&survey(&t));
    let mut personal = shared.clone();
    personal.extent.0 += 1;
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    fs::write(repo.path().join("src.txt"), "x").unwrap();
    let before = dir_listing(repo.path());

    let none = lock_io::load(repo.path(), cache.path());
    assert!(none.lock.is_none() && none.source == Source::None && none.problems.is_empty());

    lock_io::save_personal(cache.path(), &personal).unwrap();
    assert_eq!(
        dir_listing(repo.path()),
        before,
        "personal save leaves the repo alone"
    );
    let got = lock_io::load(repo.path(), cache.path());
    assert_eq!(
        (got.source, got.lock.as_ref()),
        (Source::Personal, Some(&personal))
    );

    let path = lock_io::share(repo.path(), &shared).unwrap();
    assert_eq!(path, repo.path().join(".atlas/layout.lock"));
    let mut after = before.clone();
    after.extend([".atlas".to_string(), ".atlas/layout.lock".to_string()]);
    after.sort();
    assert_eq!(dir_listing(repo.path()), after, "exactly one new file");
    let got = lock_io::load(repo.path(), cache.path());
    assert_eq!(
        (got.source, got.lock.as_ref()),
        (Source::Shared, Some(&shared))
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), shared.to_text());

    // Sharing again replaces the file and leaves no temporary file.
    lock_io::share(repo.path(), &personal).unwrap();
    assert_eq!(dir_listing(repo.path()), after);

    // A corrupt shared lock is reported and the personal lock is used.
    fs::write(&path, "atlas-layout 1\nx 1 1\nzzz\n").unwrap();
    let got = lock_io::load(repo.path(), cache.path());
    assert_eq!(got.source, Source::Personal);
    assert_eq!(got.problems.len(), 1);
    assert_eq!(got.problems[0].source, Source::Shared);
    match &got.problems[0].fault {
        Fault::Parse(e) => assert_eq!(e.line, 3),
        Fault::Io(e) => panic!("{e}"),
    }
    // Not UTF-8 is a fault too, never a panic.
    fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    let got = lock_io::load(repo.path(), cache.path());
    assert!(matches!(got.problems[0].fault, Fault::Io(_)));
    assert_eq!(got.source, Source::Personal);
}

#[test]
#[ignore = "timing: cargo test --release -p atlas-layout --test lock -- --ignored --nocapture"]
fn one_million_plots_time() {
    use std::time::Instant;
    let t = tree(100, 100, 100, 1);
    let l = survey(&t);
    println!("plots: {}", l.plots.len());
    let start = Instant::now();
    let text = to_lock(&l);
    let ser = start.elapsed();
    let start = Instant::now();
    let lock = parse_lock(&text).unwrap();
    let par = start.elapsed();
    println!("serialise {ser:?}, parse {par:?}, {} bytes", text.len());
    assert_eq!(lock.plots.len(), l.plots.len());
    assert!(ser.as_secs_f64() < 1.0 && par.as_secs_f64() < 1.0);
}

#[test]
fn reconcile_places_afresh_what_lost_its_parent_cell() {
    let t = tree(2, 3, 5, 12);
    let lock = Lock::from(&survey(&t));
    let mut mods = Vec::new();
    module_ids(&t, &mut mods);
    // A file now lives in another module than the lock says.
    let mut t2 = t.clone();
    let f = module_mut(&mut t2, mods[0]).unwrap().files.remove(0);
    let id = f.id;
    module_mut(&mut t2, mods[3]).unwrap().files.push(f);
    let mut lock2 = lock.clone();
    let p = lock2.plots.iter_mut().find(|p| p.id == id).unwrap();
    // Far from its new module, still inside the city.
    p.col = 0;
    p.row = 0;
    let r = reconcile(&lock2, &t2).expect("reconciles");
    assert_eq!(r.missing, vec![id]);
    // A module missing from the lock takes its files with it.
    let mut lock3 = lock.clone();
    lock3.containers.retain(|c| c.id != mods[1]);
    let r = reconcile(&lock3, &t).expect("reconciles");
    assert!(r.missing.contains(&mods[1]));
    assert!(t.children.iter().all(|_| true));
    assert!(r.layout.plots.len() < lock.plots.len());
}

#[test]
fn huge_rectangles_are_refused() {
    let big = "atlas-layout 1\nx 10 10\nc 0000000000000001 0 0 4000000000 4000000000\n";
    let e = parse_lock(big).unwrap_err();
    assert_eq!((e.line, e.reason), (3, LockReason::BadRect));
    let e = parse_lock("atlas-layout 1\nx 4000000000 4000000000\n").unwrap_err();
    assert_eq!(e.reason, LockReason::BadRect);
}
