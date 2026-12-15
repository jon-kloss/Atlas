//! The search service on the fixture repository, stale answers, patching
//! against a fresh build, and (ignored) timing at 1,000,000 files.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use atlas_api::search::{MatchTier, NameField, SearchBackend, Strength, TextColumn};
use atlas_api::{ErrorCode, NodeKind};
use atlas_core::RepoPath;
use atlas_graph::Store;
use atlas_graph::search::{NameIndex, NameRow};
use atlas_index::{GraphChange, IndexOptions, LinkOptions, index_cold, index_links};

use super::*;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

/// A cold index of `root` with links and measures into `path`, written
/// elsewhere and moved over it so a reader never sees half of it.
fn index_into(root: &Path, path: &Path) {
    index_with(root, path, true);
}

fn index_with(root: &Path, path: &Path, text: bool) {
    let building = path.with_extension("building");
    let _ = std::fs::remove_file(&building);
    {
        let mut store = Store::create(&building).unwrap();
        let opts = IndexOptions {
            threads: 2,
            text,
            ..IndexOptions::new(root)
        };
        index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
        let mut lopts = LinkOptions::new();
        lopts.threads = 2;
        lopts.measure = true;
        index_links(&lopts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
        store
            .raw_connection()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }
    std::fs::rename(&building, path).unwrap();
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    store: PathBuf,
    service: Arc<SearchService>,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/fixture-repo");
    copy_dir(&src, &root);
    let root = root.canonicalize().unwrap();
    let store = tmp.path().join("index.sqlite");
    index_into(&root, &store);
    let service = Arc::new(SearchService::new(Duration::from_millis(20)));
    service.opening();
    service.open(root.clone(), store.clone());
    service.settle();
    assert!(service.ready().is_some(), "the index was built");
    Fixture {
        _tmp: tmp,
        root,
        store,
        service,
    }
}

#[test]
fn no_repository_then_not_ready_then_answers() {
    let s = Arc::new(SearchService::new(Duration::ZERO));
    let e = s.search_names("a".into(), 10).unwrap_err();
    assert_eq!(e.code, ErrorCode::NoRepository);
    s.opening();
    assert_eq!(
        s.search_text("a".into(), 10).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(
        s.search_topic("a".into(), 10).unwrap_err().code,
        ErrorCode::NotFound
    );
    s.close();
    assert_eq!(
        s.search_names("a".into(), 10).unwrap_err().code,
        ErrorCode::NoRepository
    );
}

#[test]
fn a_closed_repository_answers_no_repository_never_the_old_index() {
    let f = fixture();
    assert!(
        !f.service
            .search_names("Shape".into(), 5)
            .unwrap()
            .hits
            .is_empty()
    );
    f.service.close();
    for e in [
        f.service.search_names("Shape".into(), 5).unwrap_err(),
        f.service.search_text("really".into(), 5).unwrap_err(),
        f.service.search_topic("tests".into(), 5).unwrap_err(),
    ] {
        assert_eq!(e.code, ErrorCode::NoRepository);
    }
    // Another repository opens: not ready until its index is read, and
    // feed work queued for the closed one is dropped.
    f.service.opening();
    f.service.measured();
    f.service.settle();
    assert_eq!(
        f.service.search_names("Shape".into(), 5).unwrap_err().code,
        ErrorCode::NotFound
    );
    f.service.open(f.root.clone(), f.store.clone());
    f.service.settle();
    assert!(
        !f.service
            .search_names("Shape".into(), 5)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn an_older_feed_cannot_touch_the_new_repository() {
    let f = fixture();
    let old = f.service.attach();
    let new = f.service.attach();
    old.close();
    old.open(f.root.clone(), f.store.clone());
    f.service.settle();
    // The new thread's state: pending, not closed and not the old index.
    assert_eq!(
        f.service.search_names("Shape".into(), 5).unwrap_err().code,
        ErrorCode::NotFound
    );
    new.open(f.root.clone(), f.store.clone());
    f.service.settle();
    assert!(
        !f.service
            .search_names("Shape".into(), 5)
            .unwrap()
            .hits
            .is_empty()
    );
    new.close();
    assert_eq!(
        f.service.search_names("Shape".into(), 5).unwrap_err().code,
        ErrorCode::NoRepository
    );
}

#[test]
fn names_on_the_fixture_repository() {
    let f = fixture();
    let a = f.service.search_names("Shape".into(), 10).unwrap();
    assert!(!a.cancelled);
    let first = &a.hits[0];
    assert_eq!(
        (first.kind, first.text.as_str(), first.tier, first.field),
        (NodeKind::Symbol, "Shape", MatchTier::Exact, NameField::Name)
    );
    assert_eq!(first.path.as_deref(), Some("core/src/lib.rs"));
    assert_eq!(first.matched, vec![0, 1, 2, 3, 4]);

    // A path query matches paths of files only.
    let a = f.service.search_names("core/lib".into(), 10).unwrap();
    assert!(a.hits.iter().all(|h| h.kind == NodeKind::File));
    let lib = a.hits.iter().find(|h| h.text == "core/src/lib.rs").unwrap();
    assert_eq!(lib.field, NameField::Path);

    // A qualified query.
    let a = f.service.search_names("Shape::ar".into(), 10).unwrap();
    assert_eq!(a.hits[0].field, NameField::Qualified);
    assert!(a.hits[0].text.ends_with("area"), "{:?}", a.hits[0]);

    // The empty query lists the best-ranked entries; a limit is kept and
    // more are reported.
    let a = f.service.search_names(String::new(), 3).unwrap();
    assert_eq!(a.hits.len(), 3);
    assert!(a.truncated);
    assert!(a.hits.windows(2).all(|w| w[0].rank >= w[1].rank));

    // The total counts every match, the sent ones included.
    let a = f.service.search_names("s".into(), 2).unwrap();
    assert_eq!(a.hits.len(), 2);
    assert!(a.total > 2 && !a.total_capped, "{a:?}");
    assert!(a.truncated);
    let all = f.service.search_names("s".into(), 50).unwrap();
    assert_eq!(all.total as usize, all.hits.len());
    assert!(!all.truncated);

    // Nothing matches: no error.
    let a = f.service.search_names("zzqqxx".into(), 10).unwrap();
    assert!(a.hits.is_empty() && !a.truncated);
}

#[test]
fn files_are_ranked_by_reach() {
    let f = fixture();
    let store = Store::open_read_only(&f.store).unwrap();
    let reach = store.metrics(MetricKey::Reach).unwrap();
    assert!(
        reach.iter().any(|(_, v)| *v > 0.0),
        "the fixture has some reach: {reach:?}"
    );
    let a = f.service.search_names(String::new(), 50).unwrap();
    let ranked: Vec<f32> = a.hits.iter().map(|h| h.rank).collect();
    assert!(ranked.iter().any(|r| *r > 0.0), "{ranked:?}");
    // A symbol has its file's rank.
    let repo = f.service.ready().unwrap();
    let ix = read(&repo.names);
    for e in 0..ix.len() {
        if let Some(o) = ix.owner(e) {
            assert_eq!(ix.rank(e), ix.rank(o));
        }
    }
}

#[test]
fn text_hits_carry_their_lines() {
    let f = fixture();
    let a = f.service.search_text("really".into(), 10).unwrap();
    assert!(!a.cancelled);
    let hit = a
        .hits
        .iter()
        .find(|h| h.name.ends_with("area"))
        .unwrap_or_else(|| panic!("{a:?}"));
    assert_eq!(hit.kind, NodeKind::Symbol);
    assert_eq!(hit.path, "core/src/lib.rs");
    assert!(hit.columns.contains(&TextColumn::Comment));
    assert_eq!(hit.lines.len(), 1);
    assert_eq!(hit.lines[0].text, "// Not really an area.");
    assert_eq!(hit.lines[0].line, 16);
    assert!(a.total as usize >= a.hits.len() && !a.total_capped);
    // A phrase counts only what the files confirm.
    let p = f
        .service
        .search_text("\"really an area\"".into(), 10)
        .unwrap();
    assert_eq!((p.hits.len(), p.total), (1, 1), "{p:?}");
    let p = f.service.search_text("\"an really\"".into(), 10).unwrap();
    assert_eq!((p.hits.len(), p.total), (0, 0), "{p:?}");
    // As you type: the last word is a prefix.
    let a = f.service.search_text("rea".into(), 10).unwrap();
    assert!(a.hits.iter().any(|h| h.name.ends_with("area")), "{a:?}");
}

#[test]
fn topics_group_files_with_reasons() {
    let f = fixture();
    let a = f.service.search_topic("tests".into(), 50).unwrap();
    assert_eq!(a.topic.as_deref(), Some("Tests"));
    assert!(a.counts.strong >= 2, "{a:?}");
    assert_eq!(
        a.total,
        a.counts.strong + a.counts.likely + a.counts.mentioned
    );
    let strong: Vec<&str> = a
        .hits
        .iter()
        .filter(|h| h.strength == Strength::Strong)
        .map(|h| h.path.as_str())
        .collect();
    assert!(strong.contains(&"core/tests/smoke.rs"), "{strong:?}");
    // Strong first.
    let order: Vec<Strength> = a.hits.iter().map(|h| h.strength).collect();
    let mut sorted = order.clone();
    sorted.sort_by_key(|s| *s as u8);
    assert_eq!(order, sorted);
    for h in &a.hits {
        assert!(!h.reasons.is_empty() && h.reasons.len() <= MAX_REASONS);
        assert!(h.reasons.iter().all(|r| !r.text.is_empty() && r.count >= 1));
    }
    // Not a topic: its own words, no title.
    let a = f.service.search_topic("runner".into(), 50).unwrap();
    assert_eq!(a.topic, None);
    assert!(
        a.hits.iter().any(|h| h.path == "tools/tools/main.py"),
        "{a:?}"
    );
    // No word at all.
    let a = f.service.search_topic("  ".into(), 50).unwrap();
    assert!(a.hits.is_empty() && a.topic.is_none());
}

#[test]
fn without_a_text_index_answers_say_so() {
    let f = fixture();
    index_with(&f.root, &f.store, false);
    let a = f.service.search_text("really".into(), 10).unwrap();
    assert!(a.hits.is_empty());
    assert_eq!(a.notes, vec![NO_TEXT_INDEX.to_owned()]);
    let a = f.service.search_topic("tests".into(), 10).unwrap();
    assert!(a.notes.contains(&NO_TEXT_INDEX.to_owned()), "{:?}", a.notes);
    // The other evidence still answers.
    assert!(a.counts.strong >= 2);
    // A store with it says nothing.
    index_with(&f.root, &f.store, true);
    assert!(
        f.service
            .search_text("really".into(), 10)
            .unwrap()
            .notes
            .is_empty()
    );
}

#[test]
fn a_newer_request_makes_the_older_answer_stale() {
    let f = fixture();
    let s = &f.service;
    for lane in [Lane::Names, Lane::Text, Lane::Topic] {
        let old = s.begin(lane);
        let _new = s.begin(lane);
        let cancelled = match lane {
            Lane::Names => s.names_with(old, "Shape".into(), 10).unwrap().cancelled,
            Lane::Text => s.text_with(old, "really".into(), 10).unwrap().cancelled,
            Lane::Topic => s.topic_with(old, "tests".into(), 10).unwrap().cancelled,
        };
        assert!(cancelled, "{lane:?}");
    }
    // Lanes are separate: a name request does not stop a text one.
    let t = s.begin(Lane::Text);
    let _ = s.search_names("x".into(), 5).unwrap();
    let a = s.text_with(t, "really".into(), 10).unwrap();
    assert!(!a.cancelled && !a.hits.is_empty());

    // Two text requests at once: the first stops during its pause. Both
    // tickets are taken here, in order, so which request is newer never
    // depends on how fast a thread starts; the first one's wait for its
    // pause is still what ends it.
    let slow = Arc::new(SearchService::new(Duration::from_millis(400)));
    slow.opening();
    slow.open(f.root.clone(), f.store.clone());
    slow.settle();
    let old = slow.begin(Lane::Text);
    let first = {
        let slow = slow.clone();
        std::thread::spawn(move || slow.text_with(old, "really".into(), 10).unwrap())
    };
    let new = slow.begin(Lane::Text);
    let second = slow.text_with(new, "shape".into(), 10).unwrap();
    let first = first.join().unwrap();
    assert!(first.cancelled && first.hits.is_empty());
    assert!(!second.cancelled);
}

/// The names `query` finds, as (kind, text, path).
fn found(s: &SearchService, query: &str) -> Vec<(NodeKind, String, Option<String>)> {
    s.search_names(query.into(), 50)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| (h.kind, h.text, h.path))
        .collect()
}

#[test]
fn a_patched_index_searches_like_a_fresh_build() {
    patched_against_fresh(true);
}

/// Without a measure after the change: the patched files take their
/// stored reach from the patch alone, and every hit (rank included)
/// equals a fresh build's.
#[test]
fn a_patch_ranks_its_files_like_a_fresh_build() {
    patched_against_fresh(false);
}

fn patched_against_fresh(measure: bool) {
    let f = fixture();
    // Add a file, change one, delete one.
    std::fs::write(
        f.root.join("core/src/fresh.rs"),
        "pub fn freshly_added() {}\npub struct Gadget;\n",
    )
    .unwrap();
    std::fs::write(
        f.root.join("tools/tools/main.py"),
        "def renamed_main():\n    return 1\n",
    )
    .unwrap();
    std::fs::remove_file(f.root.join("web/src/app.ts")).unwrap();
    index_into(&f.root, &f.store);

    let after = Store::open_read_only(&f.store).unwrap();
    let id_of = |p: &str| {
        let mut found = None;
        after
            .for_each_node(&[atlas_core::NodeKind::File], |n| {
                if n.path.as_bytes() == p.as_bytes() {
                    found = Some(n.id);
                }
            })
            .unwrap();
        found
    };
    let fresh = id_of("core/src/fresh.rs").unwrap();
    let main = id_of("tools/tools/main.py").unwrap();
    assert!(id_of("web/src/app.ts").is_none());
    drop(after);
    // The id of the deleted file, from the name index before the patch.
    let repo = f.service.ready().unwrap();
    let app_ts = {
        let ix = read(&repo.names);
        (0..ix.len())
            .find(|&e| ix.full_text(e) == b"web/src/app.ts")
            .map(|e| ix.id(e))
            .unwrap()
    };
    f.service.changed(&GraphChange {
        added: vec![fresh],
        removed: vec![app_ts],
        updated: vec![main],
        symbols_changed: vec![main],
        ..GraphChange::default()
    });
    if measure {
        f.service.measured();
    }
    f.service.settle();

    let fresh_build = Arc::new(SearchService::new(Duration::ZERO));
    fresh_build.opening();
    fresh_build.open(f.root.clone(), f.store.clone());
    fresh_build.settle();
    for q in [
        "", "fresh", "Gadget", "renamed", "main", "Counter", "app", "render", "web/", "s",
    ] {
        assert_eq!(found(&f.service, q), found(&fresh_build, q), "query {q:?}");
        let hits = |s: &SearchService| s.search_names(q.into(), 50).unwrap().hits;
        assert_eq!(hits(&f.service), hits(&fresh_build), "query {q:?}");
    }
    assert!(
        hits_ranked(&fresh_build),
        "the fixture has measured reach, so ranks are compared"
    );
    assert!(!found(&f.service, "freshly").is_empty());
    assert!(found(&f.service, "Counter").is_empty());
}

fn hits_ranked(s: &SearchService) -> bool {
    s.search_names(String::new(), 50)
        .unwrap()
        .hits
        .iter()
        .any(|h| h.rank > 0.0)
}

#[test]
fn utf16_positions_map_bytes_to_characters() {
    // é is 2 bytes and 1 unit, 😀 4 bytes and 2 units.
    let raw = "aé😀b".as_bytes();
    let (text, pos) = utf16_positions(raw, &[0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(text, "aé😀b");
    assert_eq!(pos, vec![0, 1, 2, 4]);
    // Bytes that are not UTF-8 are one replacement character each, as in
    // `String::from_utf8_lossy`.
    let (text, pos) = utf16_positions(&[b'x', 0xff, 0xfe, b'y'], &[0, 3]);
    assert_eq!(text, String::from_utf8_lossy(&[b'x', 0xff, 0xfe, b'y']));
    assert_eq!(pos, vec![0, 3]);
    let (_, pos) = utf16_positions(b"ab", &[9]);
    assert!(pos.is_empty());
}

#[test]
fn answers_stay_under_the_byte_budget() {
    // Long names: the budget, not the count, ends the list.
    let rows = (0..200u64).map(|i| {
        let path = format!("{}/f{i}.rs", "deep".repeat(200));
        NameRow::file(
            atlas_core::NodeId(i + 1),
            &RepoPath::from_bytes(path).unwrap(),
            0.0,
        )
    });
    let s = service_with(NameIndex::build(rows));
    let a = s.search_names("f".into(), MAX_NAME_HITS).unwrap();
    assert!(a.truncated);
    assert!(!a.hits.is_empty() && a.hits.len() < MAX_NAME_HITS as usize);
    let json = serde_json::to_vec(&a).unwrap();
    assert!(json.len() <= 8 * 1024, "{} bytes", json.len());
}

#[test]
fn split_covers_every_entry_once() {
    for (n, parts) in [(0, 4), (1, 4), (10, 3), (65_536, 64), (100, 1000)] {
        let r = split(n, parts);
        let covered: usize = r.iter().map(|r| r.len()).sum();
        assert_eq!(covered, n);
        assert!(r.windows(2).all(|w| w[0].end == w[1].start));
    }
}

/// A ready service over a name index alone (no store: names only).
fn service_with(ix: NameIndex) -> Arc<SearchService> {
    let s = Arc::new(SearchService::new(Duration::ZERO));
    *write(&s.slot) = Slot::Ready(Arc::new(SearchRepo {
        root: PathBuf::new(),
        store_path: PathBuf::new(),
        names: RwLock::new(ix),
        table: atlas_index::topic::load_table(Path::new("")),
    }));
    s
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const SYLLABLES: [&str; 16] = [
    "ka", "lo", "mi", "ne", "ru", "ta", "vo", "si", "per", "dex", "con", "han", "buf", "nod",
    "gra", "tok",
];

fn word(r: &mut Rng) -> String {
    (0..2 + r.below(3))
        .map(|_| SYLLABLES[r.below(16) as usize])
        .collect()
}

fn camel(r: &mut Rng) -> String {
    (0..1 + r.below(3))
        .map(|_| {
            let w = word(r);
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// `files` files with about `per_file` symbols each, random ranks.
fn synthetic(files: u64, per_file: u64) -> Vec<NameRow> {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let dirs: Vec<String> = (0..4000).map(|_| word(&mut r)).collect();
    let mut rows = Vec::with_capacity((files * (per_file + 1)) as usize);
    for f in 0..files {
        let depth = 1 + r.below(4);
        let mut path: Vec<String> = (0..depth)
            .map(|_| dirs[r.below(dirs.len() as u64) as usize].clone())
            .collect();
        path.push(format!("{}.rs", word(&mut r)));
        let fid = atlas_core::NodeId((f + 1) << 24);
        rows.push(NameRow::file(
            fid,
            &RepoPath::from_bytes(path.join("/")).unwrap(),
            r.below(1000) as f32,
        ));
        for s in 0..r.below(2 * per_file + 1) {
            let q = format!("{}::{}", camel(&mut r), word(&mut r));
            rows.push(NameRow::symbol(
                atlas_core::NodeId(fid.0 + s + 1),
                fid,
                q.as_bytes(),
                atlas_core::Lang::Rust,
                0.0,
            ));
        }
    }
    rows
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Name search through the service at 1,000,000 synthetic files: build,
/// first answers by query length over the pool, and the time to patch one
/// file. Printed, not asserted. `ATLAS_SEARCH_FILES` and
/// `ATLAS_SEARCH_SYMBOLS_PER_FILE` change the size.
#[test]
#[ignore]
fn timing_at_one_million_files() {
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let files = env("ATLAS_SEARCH_FILES", 1_000_000);
    let per_file = env("ATLAS_SEARCH_SYMBOLS_PER_FILE", 10);
    let rows = synthetic(files, per_file);
    let t = Instant::now();
    let ix = NameIndex::build(rows);
    println!(
        "name index: {} entries ({files} files), built in {:.0} ms, {:.0} MB",
        ix.len(),
        t.elapsed().as_secs_f64() * 1e3,
        ix.heap_bytes() as f64 / 1e6
    );
    let s = service_with(ix);
    println!(
        "search pool threads: {}",
        s.pool().map_or(1, rayon::ThreadPool::current_num_threads)
    );
    // Typing words letter by letter, as the box sends them.
    let words = ["kalo", "handex", "bufnod", "toksi", "Grane", "conper"];
    for len in 1..=6 {
        let mut times = Vec::new();
        for w in words {
            for _ in 0..5 {
                let q: String = w.chars().cycle().take(len).collect();
                let a = s.search_names(q, 20).unwrap();
                times.push(f64::from(a.ms));
            }
        }
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "query length {len}: mean {mean:.2} ms, p95 {:.2} ms, max {:.2} ms (incl. building the answer)",
            pct(&mut times.clone(), 0.95),
            pct(&mut times, 1.0)
        );
    }
    // A path query and the empty query.
    for q in [
        "kalo/ne",
        "",
        "kalo::ne",
        "grane::tok",
        "bufnod.rs",
        "kal/han/x",
    ] {
        let mut times = Vec::new();
        let mut hits = 0;
        for _ in 0..7 {
            let a = s.search_names(q.into(), 20).unwrap();
            times.push(f64::from(a.ms));
            hits = a.hits.len();
        }
        println!(
            "query {q:?}: median {:.2} ms, max {:.2} ms, {hits} hits",
            pct(&mut times.clone(), 0.5),
            pct(&mut times, 1.0)
        );
    }
    // Patching one file of the index (a save that changed its symbols).
    let repo = s.ready().unwrap();
    let mut patch_ms = Vec::new();
    let mut plan_ms = Vec::new();
    for i in 0..10u64 {
        let fid = atlas_core::NodeId((i * 1000 + 1) << 24);
        let rows = vec![
            NameRow::file(
                fid,
                &RepoPath::from_bytes(format!("a/b{i}.rs")).unwrap(),
                0.0,
            ),
            NameRow::symbol(
                atlas_core::NodeId(fid.0 + 1),
                fid,
                b"Patched::thing",
                atlas_core::Lang::Rust,
                0.0,
            ),
        ];
        let t = Instant::now();
        let plan = read(&repo.names).plan_apply(&[fid], rows);
        plan_ms.push(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        write(&repo.names).apply_plan(plan);
        patch_ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!(
        "patch one file: plan under the read lock median {:.1} ms, max {:.1} ms; write lock held median {:.3} ms, max {:.1} ms (the first patch after a build grows the columns)",
        pct(&mut plan_ms.clone(), 0.5),
        pct(&mut plan_ms, 1.0),
        pct(&mut patch_ms.clone(), 0.5),
        pct(&mut patch_ms, 1.0)
    );
    let t = Instant::now();
    let plan = read(&repo.names).plan_file_ranks(|id| (id.0 >> 24) as f32);
    let plan_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    assert!(write(&repo.names).apply_file_ranks(plan).is_ok());
    println!(
        "re-rank every file: plan under the read lock {plan_ms:.0} ms, write lock held {:.3} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let t = Instant::now();
    write(&repo.names).set_file_ranks(|id| (id.0 >> 24) as f32);
    println!(
        "re-rank every file in place (before #432): {:.0} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
}

#[test]
fn a_dropped_feed_closes_the_service_even_on_a_panic() {
    let f = fixture();
    let feed = f.service.attach();
    feed.open(f.root.clone(), f.store.clone());
    f.service.settle();
    assert!(f.service.search_names("Shape".into(), 5).is_ok());
    let r = std::thread::spawn(move || {
        let _feed = feed;
        panic!("the repository thread fails");
    })
    .join();
    assert!(r.is_err());
    assert_eq!(
        f.service.search_names("Shape".into(), 5).unwrap_err().code,
        ErrorCode::NoRepository
    );
}

#[test]
fn long_queries_are_refused_and_answers_fit_with_their_query() {
    let f = fixture();
    let long = "a".repeat(MAX_QUERY_BYTES + 1);
    for e in [
        f.service.search_names(long.clone(), 5).unwrap_err(),
        f.service.search_text(long.clone(), 5).unwrap_err(),
        f.service.search_topic(long, 5).unwrap_err(),
    ] {
        assert_eq!(e.code, ErrorCode::Refused);
    }
    // The longest query taken, with a full list of long names, stays
    // under 8 KB.
    let rows = (0..200u64).map(|i| {
        let path = format!("{}/f{i}.rs", "deep".repeat(200));
        NameRow::file(
            atlas_core::NodeId(i + 1),
            &RepoPath::from_bytes(path).unwrap(),
            0.0,
        )
    });
    let s = service_with(NameIndex::build(rows));
    let q = format!("f{}", " ".repeat(MAX_QUERY_BYTES - 1));
    let a = s.search_names(q, MAX_NAME_HITS).unwrap();
    assert!(!a.hits.is_empty());
    assert!(serde_json::to_vec(&a).unwrap().len() <= 8 * 1024);
}

#[cfg(unix)]
#[test]
fn lines_are_never_read_through_a_linked_folder() {
    let f = fixture();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("lib.rs"),
        "secret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\nsecret\n// Not really a secret.\n",
    )
    .unwrap();
    // After indexing, `core/src` becomes a link to a folder outside.
    let src = f.root.join("core/src");
    std::fs::rename(&src, f.root.join("core/src.moved")).unwrap();
    std::os::unix::fs::symlink(outside.path(), &src).unwrap();
    let a = f.service.search_text("really".into(), 10).unwrap();
    let hit = a.hits.iter().find(|h| h.name.ends_with("area")).unwrap();
    assert!(hit.lines.is_empty(), "{hit:?}");
}
