//! Determinism suite (story #93): committed inputs give committed lock files
//! byte for byte, in any input order, across runs and threads, and across a
//! reload. CI runs this on Linux, macOS and Windows against the same bytes.
//!
//! Regenerate goldens: `ATLAS_BLESS=1 cargo test -p atlas-layout --test
//! determinism`. A blessed diff means existing users' maps would change.
//! Fixtures come from `tests/fixtures/determinism/gen.py` (committed output).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use atlas_core::NodeId;
use atlas_layout::{
    Change, ContainerIn, ContainerKind, FileIn, Grouping, Layout, LiveLayout, Measure,
    SyntheticParams, UnitRef, generate, parse_lock, plan_tree, reconcile, survey, to_lock,
};

const NAMES: [&str; 3] = ["crate", "workspace", "assets"];

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/determinism")
}

/// Fixture text is read as bytes and checked for `\r`: a CRLF checkout would
/// be a failure of its own, not a pass.
fn read(name: &str) -> String {
    let bytes = fs::read(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(!bytes.contains(&b'\r'), "{name} has a carriage return");
    String::from_utf8(bytes).expect("utf-8")
}

/// FNV-1a 64 of a tag and bytes: stable ids for the fixtures.
fn fnv(tag: u8, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in std::iter::once(&tag).chain(bytes) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn file_id(path: &str) -> NodeId {
    NodeId(fnv(0, path.as_bytes()))
}

fn measure(s: &str) -> Measure {
    match s.strip_suffix('b') {
        Some(n) => Measure::AssetBytes(n.parse().unwrap()),
        None => Measure::Lines(s.parse().unwrap()),
    }
}

fn commit(s: &str) -> i64 {
    if s == "-" {
        i64::MAX
    } else {
        s.parse().unwrap()
    }
}

fn lines_of(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
}

struct Input {
    units: Vec<UnitRef>,
    files: Vec<FileIn>,
}

fn input(name: &str) -> Input {
    let text = read(&format!("{name}.txt"));
    let (mut units, mut files) = (Vec::new(), Vec::new());
    for l in lines_of(&text) {
        let w: Vec<&str> = l.split(' ').collect();
        if w[0] == "unit" {
            let root = if w[1] == "." { "" } else { w[1] };
            units.push(UnitRef {
                id: NodeId(fnv(1, root.as_bytes())),
                root: root.as_bytes().to_vec(),
                role: None,
                name: format!("u{}", units.len()),
            });
        } else {
            files.push(FileIn {
                id: file_id(w[0]),
                measure: measure(w[1]),
                first_commit: commit(w[2]),
                path: w[0].as_bytes().to_vec(),
            });
        }
    }
    Input { units, files }
}

fn plan(i: &Input) -> ContainerIn {
    plan_tree(&i.files, &i.units, &Grouping::default(), "repo")
}

/// SplitMix64 for the shuffles.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        v.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }
}

fn shuffle_tree(t: &mut ContainerIn, rng: &mut Rng) {
    shuffle(&mut t.files, rng);
    shuffle(&mut t.children, rng);
    t.children.iter_mut().for_each(|c| shuffle_tree(c, rng));
}

fn lock(l: &Layout) -> String {
    to_lock(l)
}

/// Compares `text` with the golden `file` as bytes; `ATLAS_BLESS` rewrites it.
fn golden(file: &str, text: &str) {
    let path = dir().join(file);
    if std::env::var_os("ATLAS_BLESS").is_some() {
        fs::write(&path, text).unwrap();
    }
    let want = fs::read(&path).unwrap_or_else(|e| panic!("{file}: {e} (ATLAS_BLESS=1 creates it)"));
    assert!(
        want == text.as_bytes(),
        "{file} differs from the layout code's output: first difference at byte {}",
        want.iter()
            .zip(text.as_bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(want.len().min(text.len()))
    );
}

// ---- changes ----

type Batch = Vec<Cmd>;

enum Cmd {
    Add {
        path: String,
        m: Measure,
        commit: i64,
        dir: String,
    },
    Remove(String),
    Measure(String, Measure),
    Rename {
        old: String,
        new: String,
        dir: String,
    },
}

fn batches(name: &str) -> Vec<Batch> {
    let text = read(&format!("{name}.changes.txt"));
    let mut out: Vec<Batch> = Vec::new();
    for l in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let w: Vec<&str> = l.split(' ').collect();
        if w[0] == "---" {
            out.push(Vec::new());
            continue;
        }
        let c = match w[0] {
            "add" => Cmd::Add {
                path: w[1].into(),
                m: measure(w[2]),
                commit: commit(w[3]),
                dir: w[4].into(),
            },
            "remove" => Cmd::Remove(w[1].into()),
            "measure" => Cmd::Measure(w[1].into(), measure(w[2])),
            "rename" => Cmd::Rename {
                old: w[1].into(),
                new: w[2].into(),
                dir: w[3].into(),
            },
            other => panic!("unknown change {other}"),
        };
        out.last_mut().expect("batch separator first").push(c);
    }
    assert_eq!(out.len(), 200);
    out
}

fn module<'a>(t: &'a mut ContainerIn, dir: &str) -> Option<&'a mut ContainerIn> {
    if t.kind == ContainerKind::Module && t.path == dir.as_bytes() {
        return Some(t);
    }
    t.children.iter_mut().find_map(|c| module(c, dir))
}

fn module_id(t: &ContainerIn, dir: &str) -> NodeId {
    if t.kind == ContainerKind::Module && t.path == dir.as_bytes() {
        return t.id;
    }
    t.children
        .iter()
        .map(|c| module_id(c, dir))
        .find(|&i| i != NodeId(0))
        .unwrap_or_else(|| {
            assert!(t.kind != ContainerKind::City, "no module for {dir:?}");
            NodeId(0)
        })
}

/// The tree and the live layout, advanced together by the same batches.
struct World {
    tree: ContainerIn,
    live: LiveLayout,
    /// Current path to file id, so a rename keeps the id.
    ids: BTreeMap<String, NodeId>,
}

impl World {
    fn new(name: &str) -> World {
        let i = input(name);
        let tree = plan(&i);
        let live = LiveLayout::from_layout(survey(&tree), &tree).expect("valid survey");
        let ids = i
            .files
            .iter()
            .map(|f| (String::from_utf8(f.path.clone()).unwrap(), f.id))
            .collect();
        World { tree, live, ids }
    }

    fn apply(&mut self, batch: &Batch) {
        let mut changes = Vec::new();
        for c in batch {
            match c {
                Cmd::Add {
                    path,
                    m,
                    commit,
                    dir,
                } => {
                    let f = FileIn {
                        id: file_id(path),
                        measure: *m,
                        first_commit: *commit,
                        path: path.as_bytes().to_vec(),
                    };
                    self.ids.insert(path.clone(), f.id);
                    let parent = module_id(&self.tree, dir);
                    module(&mut self.tree, dir)
                        .expect("module")
                        .files
                        .push(f.clone());
                    changes.push(Change::Add(f, parent));
                }
                Cmd::Remove(path) => {
                    let id = self.ids.remove(path).expect("file exists");
                    remove(&mut self.tree, id);
                    changes.push(Change::Remove(id));
                }
                Cmd::Measure(path, m) => {
                    let id = self.ids[path];
                    for_file(&mut self.tree, id, &mut |f| f.measure = *m);
                    changes.push(Change::Measure(id, *m));
                }
                Cmd::Rename { old, new, dir } => {
                    let id = self.ids.remove(old).expect("file exists");
                    self.ids.insert(new.clone(), id);
                    let mut f = remove(&mut self.tree, id).expect("file in tree");
                    f.path = new.as_bytes().to_vec();
                    let parent = module_id(&self.tree, dir);
                    module(&mut self.tree, dir).expect("module").files.push(f);
                    changes.push(Change::Rename {
                        id,
                        new_path: new.as_bytes().to_vec(),
                        new_parent: parent,
                    });
                }
            }
        }
        self.live.apply(&changes).expect("batch applies");
    }
}

fn remove(t: &mut ContainerIn, id: NodeId) -> Option<FileIn> {
    if let Some(i) = t.files.iter().position(|f| f.id == id) {
        return Some(t.files.remove(i));
    }
    t.children.iter_mut().find_map(|c| remove(c, id))
}

fn for_file(t: &mut ContainerIn, id: NodeId, f: &mut dyn FnMut(&mut FileIn)) {
    t.files.iter_mut().filter(|x| x.id == id).for_each(&mut *f);
    t.children.iter_mut().for_each(|c| for_file(c, id, f));
}

// ---- tests ----

/// (1) The goldens, first survey and after 200 change batches.
#[test]
fn golden_locks() {
    for name in NAMES {
        let mut w = World::new(name);
        golden(&format!("{name}.lock"), &lock(&survey(&w.tree)));
        for b in &batches(name) {
            w.apply(b);
        }
        golden(&format!("{name}.after.lock"), &lock(&w.live.layout()));
    }
}

#[test]
fn goldens_have_substance() {
    // Guards against a golden that proves nothing: regions in the workspace,
    // annexes after changes somewhere, every golden parses.
    let ws = read("workspace.lock");
    assert!(ws.lines().any(|l| l.starts_with("c ")));
    let mut annexes = 0;
    for name in NAMES {
        parse_lock(&read(&format!("{name}.lock"))).expect("parses");
        let after = read(&format!("{name}.after.lock"));
        parse_lock(&after).expect("parses");
        annexes += after.lines().filter(|l| l.starts_with("a ")).count();
    }
    assert!(annexes > 0, "no fixture reaches an annex");
    let t = plan(&input("workspace"));
    assert!(t.children.iter().any(|c| c.kind == ContainerKind::Region));
}

/// (2) Twice in one process, and in two concurrent threads (this checks that
/// nothing shared leaks between runs; the layout code itself is single-threaded).
#[test]
fn repeat_runs_and_threads_agree() {
    for name in NAMES {
        let run = move || {
            let mut w = World::new(name);
            let first = lock(&survey(&w.tree));
            for b in &batches(name) {
                w.apply(b);
            }
            (first, lock(&w.live.layout()))
        };
        let a = run();
        let b = run();
        assert!(a == b, "{name}: two runs differ");
        let h: Vec<_> = (0..2).map(|_| std::thread::spawn(run)).collect();
        for t in h {
            assert!(t.join().unwrap() == a, "{name}: a thread differs");
        }
    }
}

/// (3) Any input order: file list, unit list, and the tree's own order.
#[test]
fn input_order_does_not_matter() {
    for name in NAMES {
        let want = read(&format!("{name}.lock"));
        let base = input(name);
        for seed in 1..=10u64 {
            let mut rng = Rng(seed * 0x1234_5678_9abc);
            let mut i = Input {
                units: base.units.clone(),
                files: base.files.clone(),
            };
            shuffle(&mut i.files, &mut rng);
            shuffle(&mut i.units, &mut rng);
            let t = plan(&i);
            assert!(lock(&survey(&t)) == want, "{name}: plan order, seed {seed}");
            let mut t = plan(&base);
            shuffle_tree(&mut t, &mut rng);
            assert!(lock(&survey(&t)) == want, "{name}: tree order, seed {seed}");
        }
    }
}

/// (4) Changes after a reload from the lock equal changes in memory.
#[test]
fn reload_then_changes_equals_memory() {
    for name in NAMES {
        let all = batches(name);
        let mut mem = World::new(name);
        for b in &all[..100] {
            mem.apply(b);
        }
        let mid = lock(&mem.live.layout());
        let r = reconcile(&parse_lock(&mid).expect("parses"), &mem.tree).expect("reconciles");
        assert!(r.missing.is_empty() && r.unknown.is_empty(), "{name}");
        assert!(
            r.layout == mem.live.layout(),
            "{name}: layout differs after reload"
        );
        let mut re = World {
            live: LiveLayout::from_layout(r.layout, &mem.tree).expect("valid"),
            tree: mem.tree.clone(),
            ids: mem.ids.clone(),
        };
        for b in &all[100..] {
            mem.apply(b);
            re.apply(b);
            assert!(
                lock(&mem.live.layout()) == lock(&re.live.layout()),
                "{name}"
            );
        }
        // Read only, never blessed here: `golden_locks` owns the file.
        let want = read(&format!("{name}.after.lock"));
        assert!(
            lock(&re.live.layout()) == want,
            "{name}: reload differs from the golden"
        );
    }
}

/// (5) The generated 1,000,000-file city, hashed with FNV-1a over every plot.
#[test]
fn million_file_city_hash_is_pinned() {
    let city = generate(&SyntheticParams {
        buildings: 1_000_000,
        ..SyntheticParams::default()
    });
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for b in &city.buildings {
        eat(&b.col.to_le_bytes());
        eat(&b.row.to_le_bytes());
        eat(&[b.bucket]);
        eat(&b.module.to_le_bytes());
    }
    assert_eq!(city.buildings.len(), 1_000_000);
    assert_eq!(h, PINNED_HASH_1M, "extent {:?}", city.extent);
}
const PINNED_HASH_1M: u64 = 4_925_528_474_341_956_532;
