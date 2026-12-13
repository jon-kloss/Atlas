//! Topic search over the store (story #347): evidence from kinds, paths and
//! names; the whole-word rule; order and determinism; missing evidence; and
//! the cost at 1,000,000 synthetic files (ignored).

use atlas_core::{FileKind, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::search::{NameIndex, NameRow};
use atlas_graph::topic::{
    Evidence, Source, Strength, TopicOptions, TopicResult, TopicSearch, TopicTable, resolve, search,
};
use atlas_graph::{NodeRow, Store};

fn node(id: u64, kind: NodeKind, path: &str, name: &str, file: Option<u64>) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: None,
        kind,
        subkind: Subkind(0),
        name: name.into(),
        path: RepoPath::from_bytes(path).unwrap(),
        file: file.map(NodeId),
        start_line: 1,
        end_line: 2,
        lang: Lang::Python,
        flags: NodeFlags::default(),
        content_hash: None,
    }
}

fn file(id: u64, path: &str, kind: FileKind) -> NodeRow {
    let mut n = node(id, NodeKind::File, path, "", None);
    n.subkind = Subkind::from(kind);
    n
}

fn fixture() -> Store {
    let mut rows = vec![
        file(10, "app/db/session.py", FileKind::Source),
        file(11, "app/migrations/0001_init.py", FileKind::Data),
        file(12, "app/debug.py", FileKind::Source),
        file(13, "app/util.py", FileKind::Source),
        file(14, "vendor/sqlalchemy/engine.py", FileKind::Source),
        file(15, "tests/test_db.py", FileKind::Test),
        file(16, "app/Database.py", FileKind::Source),
        file(17, ".env", FileKind::Config),
        // Negative as i64: crosses the signed order.
        file(u64::MAX - 1, "app/store/repo_db.py", FileKind::Source),
        node(100, NodeKind::Symbol, "app/debug.py", "dbg", Some(12)),
        node(
            101,
            NodeKind::Symbol,
            "app/debug.py",
            "DbgPrinter",
            Some(12),
        ),
        node(
            102,
            NodeKind::Symbol,
            "app/util.py",
            "get_db_pool",
            Some(13),
        ),
        node(
            103,
            NodeKind::Symbol,
            "app/util.py",
            "openDbConnection",
            Some(13),
        ),
        node(
            104,
            NodeKind::Symbol,
            "vendor/sqlalchemy/engine.py",
            "connect_db",
            Some(14),
        ),
    ];
    rows[4].flags = NodeFlags::VENDORED;
    let mut store = Store::in_memory().unwrap();
    store.write(|w| w.upsert_nodes(&rows)).unwrap();
    store
}

fn paths(r: &TopicResult) -> Vec<(&str, Strength)> {
    r.matches
        .iter()
        .map(|m| (m.path.as_str(), m.strength))
        .collect()
}

fn run(store: &Store, names: &NameIndex, q: &str) -> TopicResult {
    search(
        store,
        names,
        &TopicTable::shipped(),
        q,
        TopicOptions::default(),
    )
    .unwrap()
    .unwrap()
}

#[test]
fn kinds_paths_and_names_with_whole_words() {
    let store = fixture();
    let names = NameIndex::from_store(&store).unwrap();
    let r = run(&store, &names, "database");
    assert!(!r.fallback);
    assert_eq!(r.topic.id, "database");
    let got = paths(&r);
    assert_eq!(
        got,
        [
            ("app/migrations/0001_init.py", Strength::Strong),
            // Equal scores: by id as stored (signed), so the big id first.
            ("app/store/repo_db.py", Strength::Likely),
            ("app/db/session.py", Strength::Likely),
            ("tests/test_db.py", Strength::Likely),
            ("app/Database.py", Strength::Likely),
            ("app/util.py", Strength::Likely),
        ]
    );
    // `dbg` and `DbgPrinter` are not `db`; the vendored file is left out.
    assert!(
        !got.iter()
            .any(|(p, _)| p.contains("debug") || p.contains("vendor"))
    );
    let util = r.matches.iter().find(|m| m.path == "app/util.py").unwrap();
    let ev: Vec<String> = util.reasons.iter().map(|x| x.evidence.describe()).collect();
    assert_eq!(ev, ["name get_db_pool has db"]);
    assert_eq!(util.reasons[0].count, 2);
    let mig = &r.matches[0];
    assert_eq!(mig.reasons[0].evidence, Evidence::Kind(FileKind::Data));
    assert_eq!(
        mig.reasons[1].evidence,
        Evidence::Folder("migrations".into())
    );
    assert_eq!(r.counts, [1, 5, 0]);
    // Text evidence is reported missing, not an error.
    let text = r.sources.iter().find(|s| s.source == Source::Text).unwrap();
    assert!(!text.available);
}

#[test]
fn order_does_not_depend_on_the_name_index_order() {
    let store = fixture();
    let a = NameIndex::from_store(&store).unwrap();
    let mut rows = Vec::new();
    store
        .for_each_node(&[NodeKind::File, NodeKind::Symbol], |n| {
            rows.push(NameRow::from_node(&n).unwrap())
        })
        .unwrap();
    rows.reverse();
    let b = NameIndex::build(rows);
    for q in ["database", "tests", "db", "connection", "config"] {
        let x = run(&store, &a, q);
        assert_eq!(x, run(&store, &a, q), "{q} repeats");
        assert_eq!(x, run(&store, &b, q), "{q} in another entry order");
    }
}

#[test]
fn a_dotfile_is_named_by_what_follows_the_dot() {
    let store = fixture();
    let names = NameIndex::from_store(&store).unwrap();
    let r = run(&store, &names, "config");
    let env = r.matches.iter().find(|m| m.path == ".env").unwrap();
    let ev: Vec<String> = env.reasons.iter().map(|x| x.evidence.describe()).collect();
    assert_eq!(ev, ["configuration file", "file name has env"]);
}

#[test]
fn unknown_words_fall_back_and_empty_queries_give_nothing() {
    let store = fixture();
    let names = NameIndex::from_store(&store).unwrap();
    let r = run(&store, &names, "pool");
    assert!(r.fallback);
    assert_eq!(r.topic.words, ["pool"]);
    assert_eq!(paths(&r), [("app/util.py", Strength::Likely)]);
    let r = run(&store, &names, "zzqx");
    assert!(r.fallback && r.matches.is_empty());
    let t = TopicTable::shipped();
    for q in ["", "  ", "x", "!!", "\0"] {
        assert!(resolve(&t, q).is_none(), "{q:?}");
        assert!(
            search(&store, &names, &t, q, TopicOptions::default())
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn an_empty_store_answers_with_nothing() {
    let store = Store::in_memory().unwrap();
    let names = NameIndex::from_store(&store).unwrap();
    let r = run(&store, &names, "API");
    assert_eq!(r.topic.id, "api");
    assert!(r.matches.is_empty());
    assert_eq!(r.counts, [0, 0, 0]);
}

#[test]
fn caller_evidence_merges_and_limits_hold() {
    let store = fixture();
    let names = NameIndex::from_store(&store).unwrap();
    let table = TopicTable::shipped();
    let (topic, fb) = resolve(&table, "db").unwrap();
    let opts = TopicOptions {
        limit: 2,
        max_reasons: 1,
        mentioned: false,
        ..TopicOptions::default()
    };
    let mut s = TopicSearch::new(&store, &names, topic, fb, opts);
    s.run_store().unwrap();
    let mut imp =
        atlas_graph::topic::Reason::new(Evidence::Imports("sqlalchemy".into()), NodeId(13));
    imp.line = Some(1);
    let comment = atlas_graph::topic::Reason::new(Evidence::Comment("database".into()), NodeId(12));
    s.add(
        vec![(NodeId(13), imp), (NodeId(12), comment)],
        atlas_graph::topic::SourceReport {
            source: Source::Imports,
            available: true,
            found: 0,
            truncated: false,
            ms: None,
            note: String::new(),
        },
    );
    let r = s.finish().unwrap();
    // util.py is Strong now, after the migration (kind and folder);
    // debug.py (Mentioned only) is left out.
    assert_eq!(
        paths(&r),
        [
            ("app/migrations/0001_init.py", Strength::Strong),
            ("app/util.py", Strength::Strong)
        ]
    );
    let util = &r.matches[1];
    assert_eq!(
        util.reasons[0].evidence,
        Evidence::Imports("sqlalchemy".into())
    );
    assert_eq!(util.reasons[0].line, Some(1));
    assert_eq!((util.reasons.len(), util.more_reasons), (1, 1));
    assert_eq!(r.counts[2], 0);
    assert_eq!(r.sources.last().unwrap().found, 2);
}

// --- cost at scale -------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const WORDS: &[&str] = &[
    "get", "set", "load", "save", "user", "order", "item", "list", "map", "node", "tree", "parse",
    "read", "write", "file", "path", "cache", "store", "query", "db", "api", "route", "test",
    "config", "error", "log", "render", "view", "model", "event", "queue", "job", "auth", "token",
    "http", "client", "server", "state", "value", "data", "index", "search",
];
const FOLDERS: &[&str] = &[
    "src",
    "lib",
    "core",
    "util",
    "api",
    "db",
    "models",
    "views",
    "tests",
    "config",
    "handlers",
    "net",
    "io",
    "ui",
    "components",
    "services",
    "jobs",
    "auth",
    "render",
    "store",
];

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// One million files (`ATLAS_TOPIC_FILES` changes it) in a store, about 10
/// symbols each in the name index (`ATLAS_TOPIC_SYMBOLS_PER_FILE`). Prints
/// each store evidence query's time for four topics. No text index: the
/// text and import queries are measured on real repositories.
#[test]
#[ignore]
fn timing_at_one_million_files() {
    let files: u64 = std::env::var("ATLAS_TOPIC_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let per: u64 = std::env::var("ATLAS_TOPIC_SYMBOLS_PER_FILE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let t = std::time::Instant::now();
    let mut store = Store::in_memory().unwrap();
    let mut names = Vec::with_capacity((files * (per + 1)) as usize);
    let mut batch = Vec::new();
    for f in 0..files {
        let depth = 1 + r.below(4);
        let mut path = String::new();
        for _ in 0..depth {
            path.push_str(FOLDERS[r.below(FOLDERS.len() as u64) as usize]);
            path.push('/');
        }
        path.push_str(&format!(
            "{}_{}{f}.py",
            WORDS[r.below(WORDS.len() as u64) as usize],
            WORDS[r.below(WORDS.len() as u64) as usize]
        ));
        let kind = match r.below(20) {
            0 | 1 => FileKind::Test,
            2 => FileKind::Config,
            3 => FileKind::Data,
            _ => FileKind::Source,
        };
        let id = f + 1;
        let row = file(id, &path, kind);
        names.push(NameRow::from_node(&row).unwrap());
        batch.push(row);
        for s in 0..per {
            let q = format!(
                "{}{}{}",
                WORDS[r.below(WORDS.len() as u64) as usize],
                capital(WORDS[r.below(WORDS.len() as u64) as usize]),
                s
            );
            names.push(NameRow::symbol(
                NodeId(files + 1 + f * per + s),
                NodeId(id),
                q.as_bytes(),
                Lang::Python,
                0.0,
            ));
        }
        if batch.len() == 50_000 {
            store.write(|w| w.upsert_nodes(&batch)).unwrap();
            batch.clear();
        }
    }
    store.write(|w| w.upsert_nodes(&batch)).unwrap();
    let names = NameIndex::build(names);
    println!(
        "built: {files} files, {} name entries in {:.0} ms",
        names.len(),
        ms(t.elapsed())
    );
    let table = TopicTable::shipped();
    for q in ["database", "API", "tests", "config"] {
        let (topic, fb) = resolve(&table, q).unwrap();
        let mut s = TopicSearch::new(&store, &names, topic, fb, TopicOptions::default());
        let mut times = Vec::new();
        let t = std::time::Instant::now();
        s.kinds().unwrap();
        times.push(("kinds", ms(t.elapsed())));
        let t = std::time::Instant::now();
        s.paths();
        times.push(("paths", ms(t.elapsed())));
        let t = std::time::Instant::now();
        s.symbol_names();
        times.push(("names", ms(t.elapsed())));
        let found: u64 = s.sources.iter().map(|x| x.found).sum();
        let t = std::time::Instant::now();
        let res = s.finish().unwrap();
        times.push(("merge", ms(t.elapsed())));
        let total: f64 = times.iter().map(|x| x.1).sum();
        let parts: Vec<String> = times
            .iter()
            .map(|(n, v)| format!("{n} {v:.0} ms"))
            .collect();
        println!(
            "{q:<9} {} | total {total:.0} ms | {found} reasons, matches {:?}",
            parts.join(", "),
            res.counts
        );
    }
}

fn capital(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}
