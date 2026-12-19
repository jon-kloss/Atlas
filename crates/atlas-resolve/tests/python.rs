//! The Python resolver on a fixture package parsed by `atlas-parse`, on
//! small in-memory repositories, and (ignored) a measurement on `django`.
//!
//! `ATLAS_BLESS=1 cargo test -p atlas-resolve --test python` rewrites
//! `tests/fixtures/py_pkg/expected.edges.txt`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use atlas_core::{FileRefs, Lang, NodeFlags, NodeId, NodeKind, RefKind, RepoPath};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileEdges, FileInput, Registry, Repo, SymbolIn, UnitIn, resolve_all, total_stats,
};
use atlas_resolve::lang::{self, Manifests, python};

/// Parsed files, owned; [`Loaded::repo`] borrows it.
struct Loaded {
    files: Vec<(RepoPath, Option<NodeId>, Vec<SymbolIn>, FileRefs)>,
    units: Vec<(NodeId, RepoPath, String)>,
    manifests: Arc<Manifests>,
    parse_secs: f64,
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/py_pkg")
}

fn collect(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry"))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "__pycache__" || name == "node_modules" {
            continue;
        }
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if e.file_type().expect("type").is_dir() {
            collect(&e.path(), &r, out);
        } else {
            out.push((r, e.path()));
        }
    }
}

fn load_disk(root: &Path) -> Loaded {
    load(&read_disk(root))
}

fn read_disk(root: &Path) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    collect(root, "", &mut paths);
    paths
        .into_iter()
        .filter(|(r, _)| r.ends_with(".py") || r.ends_with(".pyi") || r.ends_with("pyproject.toml"))
        .filter_map(|(r, p)| std::fs::read_to_string(p).ok().map(|s| (r, s)))
        .collect()
}

/// Units come from `pyproject.toml` and `setup.py` files, as the walk does.
fn load(sources: &[(String, String)]) -> Loaded {
    let mut units = Vec::new();
    let mut manifests = Manifests::new();
    for (p, text) in sources {
        let rp = RepoPath::from_bytes(p.as_bytes()).expect("path");
        if p.ends_with("pyproject.toml") || p.ends_with("setup.py") {
            let root = rp.parent().unwrap_or_default();
            units.push((NodeId::derive(&root, "", NodeKind::Unit), root, "u".into()));
        }
        if p.ends_with("pyproject.toml") {
            manifests.insert(rp, text.clone());
        }
    }
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let mut files = Vec::new();
    let t = Instant::now();
    for (p, text) in sources {
        if !(p.ends_with(".py") || p.ends_with(".pyi")) {
            continue;
        }
        let path = RepoPath::from_bytes(p.as_bytes()).expect("path");
        let parsed = extract_file(&mut ctx, Lang::Python, text.as_bytes());
        let symbols = parsed
            .symbols
            .iter()
            .map(|s| SymbolIn {
                id: if s.ordinal == 0 {
                    NodeId::derive(&path, &s.qualified, NodeKind::Symbol)
                } else {
                    NodeId::derive_salted(&path, &s.qualified, NodeKind::Symbol, s.ordinal.into())
                },
                name: s.name.clone(),
                qualified: s.qualified.clone(),
                kind: s.kind,
                parent: s.parent,
                exported: s.exported,
                start_line: s.start_line,
                end_line: s.end_line,
            })
            .collect();
        let unit = units
            .iter()
            .filter(|(_, r, _)| {
                let r = String::from_utf8_lossy(r.as_bytes()).into_owned();
                r.is_empty() || p.starts_with(&format!("{r}/"))
            })
            .max_by_key(|(_, r, _)| r.as_bytes().len())
            .map(|u| u.0);
        files.push((path, unit, symbols, parsed.refs));
    }
    Loaded {
        files,
        units,
        manifests: Arc::new(manifests),
        parse_secs: t.elapsed().as_secs_f64(),
    }
}

impl Loaded {
    fn repo(&self, reverse: bool) -> Repo<'_> {
        self.repo_flagged(reverse, NodeFlags::EMPTY)
    }

    /// Every file with `flags`.
    fn repo_flagged(&self, reverse: bool, flags: NodeFlags) -> Repo<'_> {
        let mut files: Vec<FileInput> = self
            .files
            .iter()
            .map(|(p, u, s, r)| FileInput {
                file: NodeId::derive(p, "", NodeKind::File),
                path: p,
                lang: Lang::Python,
                unit: *u,
                flags,
                symbols: s,
                refs: r,
            })
            .collect();
        let mut units: Vec<UnitIn> = self
            .units
            .iter()
            .map(|(id, root, name)| UnitIn {
                id: *id,
                root,
                manifest: "pyproject.toml",
                name,
            })
            .collect();
        if reverse {
            files.reverse();
            units.reverse();
        }
        Repo::new(files, units).expect("repo")
    }

    fn registry(&self) -> Registry {
        let mut reg = Registry::baseline();
        for r in lang::all(self.manifests.clone()) {
            reg.register(r);
        }
        reg
    }
}

fn names(repo: &Repo) -> HashMap<NodeId, String> {
    let mut n = HashMap::new();
    for f in repo.files() {
        let p = String::from_utf8_lossy(f.path.as_bytes()).into_owned();
        for s in f.symbols {
            n.insert(s.id, format!("{p}#{}", s.qualified));
        }
        n.insert(f.file, p);
    }
    n
}

fn render(repo: &Repo, out: &[FileEdges]) -> String {
    let n = names(repo);
    let mut lines: Vec<String> = out
        .iter()
        .flat_map(|f| &f.edges)
        .map(|e| {
            format!(
                "{:?} {:?} {} -> {} x{}",
                e.kind, e.confidence, n[&e.src], n[&e.dst], e.count
            )
        })
        .collect();
    lines.sort();
    let mut s = lines.join("\n");
    s.push_str("\n\n");
    s.push_str(&total_stats(out).to_string());
    s
}

/// Edges of an in-memory repository as `Kind Confidence src -> dst` lines
/// (counts left out), sorted.
fn edges_of(files: &[(&str, &str)]) -> Vec<String> {
    let l = load(
        &files
            .iter()
            .map(|(p, s)| (p.to_string(), s.to_string()))
            .collect::<Vec<_>>(),
    );
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    render(&repo, &out)
        .lines()
        .take_while(|l| !l.is_empty())
        .map(|l| l.rsplit_once(" x").map_or(l, |(a, _)| a).to_owned())
        .collect()
}

fn has(edges: &[String], line: &str) -> bool {
    edges.iter().any(|e| e == line)
}

#[test]
fn fixture_package_matches_expected_edges() {
    let l = load_disk(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let got = render(&repo, &out);
    let path = fixture().join("expected.edges.txt");
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(&path, &got).expect("write expected edges");
    }
    let want = std::fs::read_to_string(&path).expect("expected edges exist");
    assert_eq!(got, want, "run with ATLAS_BLESS=1 to rewrite");
}

#[test]
fn same_output_for_any_thread_count_and_input_order() {
    let l = load_disk(&fixture());
    let a = {
        let repo = l.repo(false);
        render(&repo, &resolve_all(&repo, &l.registry(), 1))
    };
    for (threads, reverse) in [(4, false), (1, true), (8, true)] {
        let repo = l.repo(reverse);
        let b = render(&repo, &resolve_all(&repo, &l.registry(), threads));
        assert_eq!(a, b, "threads {threads}, reversed {reverse}");
    }
}

/// Story #438: the Python types are built in parallel when the state is
/// prepared on a rayon pool. Eight copies of the fixture (over the files a
/// parallel task takes), prepared on this thread and on pools of 2 and 4
/// threads, resolve the same.
#[test]
fn prepared_on_a_pool_resolves_as_prepared_on_one_thread() {
    let one = read_disk(&fixture());
    let many: Vec<(String, String)> = (0..8)
        .flat_map(|k| {
            one.iter()
                .map(move |(p, t)| (format!("c{k}/{p}"), t.clone()))
        })
        .collect();
    let l = load(&many);
    let repo = l.repo(false);
    let a = render(&repo, &resolve_all(&repo, &l.registry(), 1));
    for threads in [2, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let b = pool.install(|| render(&repo, &resolve_all(&repo, &l.registry(), 1)));
        assert_eq!(a, b, "a pool of {threads}");
    }
}

/// Story #438: no resolver reads a file's flags (`atlas-index` keeps its
/// resolver state across a change of flags on that ground): every flag set
/// on every file resolves as none.
#[test]
fn file_flags_change_no_edge() {
    let l = load_disk(&fixture());
    let plain = l.repo(false);
    let a = render(&plain, &resolve_all(&plain, &l.registry(), 1));
    let flagged = l.repo_flagged(false, NodeFlags(u32::MAX));
    let b = render(&flagged, &resolve_all(&flagged, &l.registry(), 1));
    assert_eq!(a, b);
}

#[test]
fn survey_of_the_fixture() {
    let l = load_disk(&fixture());
    let repo = l.repo(false);
    let s = python::survey(&repo, &l.manifests);
    assert_eq!(s.roots, ["", "src", "tools"], "{s:?}");
    assert_eq!(s.python_files, l.files.len());
}

#[test]
fn absolute_import_and_module_symbol() {
    let e = edges_of(&[
        ("a/__init__.py", ""),
        ("a/m.py", "def f():\n    pass\nclass K:\n    pass\n"),
        (
            "main.py",
            "import a.m\nfrom a.m import f, K\n\ndef g():\n    f()\n    a.m.f()\n    return K()\n",
        ),
    ]);
    assert!(has(&e, "Imports Resolved main.py -> a/m.py"), "{e:#?}");
    assert!(has(&e, "Calls Resolved main.py#g -> a/m.py#f"), "{e:#?}");
    assert!(has(&e, "Calls Resolved main.py#g -> a/m.py#K"), "{e:#?}");
}

#[test]
fn relative_levels_one_and_two_and_submodule() {
    let e = edges_of(&[
        ("p/__init__.py", ""),
        ("p/top.py", "def t():\n    pass\n"),
        ("p/q/__init__.py", ""),
        ("p/q/sibling.py", "def s():\n    pass\n"),
        (
            "p/q/leaf.py",
            "from . import sibling\nfrom .. import top\nfrom ..top import t\n\ndef x():\n    sibling.s()\n    top.t()\n    t()\n",
        ),
    ]);
    assert!(
        has(&e, "Imports Resolved p/q/leaf.py -> p/q/sibling.py"),
        "{e:#?}"
    );
    assert!(
        has(&e, "Imports Resolved p/q/leaf.py -> p/top.py"),
        "{e:#?}"
    );
    assert!(
        has(&e, "Calls Resolved p/q/leaf.py#x -> p/q/sibling.py#s"),
        "{e:#?}"
    );
    assert!(
        has(&e, "Calls Resolved p/q/leaf.py#x -> p/top.py#t"),
        "{e:#?}"
    );
}

#[test]
fn symbol_through_an_init_reexport_imports_the_defining_file_and_the_package() {
    let e = edges_of(&[
        ("pkg/__init__.py", "from .impl import thing\n"),
        ("pkg/impl.py", "def thing():\n    pass\n"),
        ("use.py", "from pkg import thing\n\ndef u():\n    thing()\n"),
    ]);
    assert!(has(&e, "Imports Resolved use.py -> pkg/impl.py"), "{e:#?}");
    // The statement also runs the package it names (story #405).
    assert!(
        has(&e, "Imports Resolved use.py -> pkg/__init__.py"),
        "{e:#?}"
    );
    assert!(
        has(&e, "Calls Resolved use.py#u -> pkg/impl.py#thing"),
        "{e:#?}"
    );
}

#[test]
fn star_import_binds_public_names_only() {
    let e = edges_of(&[
        ("m/__init__.py", ""),
        (
            "m/s.py",
            "__all__ = ['shown']\n\ndef shown():\n    pass\n\ndef hidden():\n    pass\n",
        ),
        (
            "use.py",
            "from m.s import *\n\ndef u():\n    shown()\n    hidden()\n",
        ),
    ]);
    assert!(has(&e, "Imports Resolved use.py -> m/s.py"), "{e:#?}");
    assert!(has(&e, "Calls Resolved use.py#u -> m/s.py#shown"), "{e:#?}");
    // `hidden` is not in `__all__`: only the core's name fallback finds it.
    assert!(
        !has(&e, "Calls Resolved use.py#u -> m/s.py#hidden"),
        "{e:#?}"
    );
}

#[test]
fn alias_and_function_local_import() {
    let e = edges_of(&[
        ("a.py", "def fa():\n    pass\n"),
        ("b.py", "def fb():\n    pass\n"),
        (
            "use.py",
            "import a as alias\nfrom b import fb as other\n\ndef one():\n    from a import fa\n    fa()\n    alias.fa()\n    other()\n\ndef two():\n    fa()\n",
        ),
    ]);
    assert!(has(&e, "Calls Resolved use.py#one -> a.py#fa"), "{e:#?}");
    assert!(has(&e, "Calls Resolved use.py#one -> b.py#fb"), "{e:#?}");
    // `fa` is bound only inside `one`; `two` gets it from the unique-name
    // fallback at Likely, not from the import.
    assert!(!has(&e, "Calls Resolved use.py#two -> a.py#fa"), "{e:#?}");
}

#[test]
fn namespace_package_without_init() {
    let e = edges_of(&[
        ("ns/mod.py", "def m():\n    pass\n"),
        (
            "use.py",
            "import ns.mod\nfrom ns import mod as mm\n\ndef u():\n    ns.mod.m()\n    mm.m()\n",
        ),
    ]);
    assert!(has(&e, "Imports Resolved use.py -> ns/mod.py"), "{e:#?}");
    assert!(has(&e, "Calls Resolved use.py#u -> ns/mod.py#m"), "{e:#?}");
}

#[test]
fn two_roots_with_the_same_name_are_likely_and_own_root_wins() {
    let files = [
        ("pyproject.toml", "[project]\nname='x'\n"),
        ("common.py", "def f():\n    pass\n"),
        ("src/common.py", "def f():\n    pass\n"),
        ("src/pkg/__init__.py", ""),
        ("src/pkg/in_src.py", "from common import f\n"),
        ("top.py", "from common import f\n"),
    ];
    let e = edges_of(&files);
    assert!(
        has(&e, "Imports Likely src/pkg/in_src.py -> src/common.py"),
        "{e:#?}"
    );
    assert!(has(&e, "Imports Likely top.py -> common.py"), "{e:#?}");
}

#[test]
fn reexport_cycle_terminates() {
    let e = edges_of(&[
        ("a/__init__.py", "from b import X\n"),
        ("b/__init__.py", "from a import X\n"),
        ("use.py", "from a import X\n\ndef u():\n    X()\n"),
    ]);
    // Followed in a circle, X is never defined: edge to the module only
    // where the module is known, no hang.
    assert!(!e.iter().any(|l| l.contains("use.py#u ->")), "{e:#?}");
}

#[test]
fn outside_imports_are_counted_and_make_no_edge() {
    let l = load(&[
        (
            "use.py".into(),
            "import os\nimport json.decoder\nfrom collections import OrderedDict\nfrom requests import get\n\ndef u():\n    os.path.join('a')\n    OrderedDict()\n    get('x')\n".into(),
        ),
    ]);
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let s = total_stats(&out);
    let i = s.imports[&Lang::Python];
    assert_eq!(
        (i.seen, i.outside, i.unresolved, i.edges),
        (4, 4, 0, 0),
        "{s}"
    );
    let c = s.refs[&(Lang::Python, RefKind::Call)];
    assert_eq!(c.outside, 3, "{s}");
    assert!(out.iter().all(|f| f.edges.is_empty()));
}

#[test]
fn class_attribute_and_self_calls() {
    let e = edges_of(&[(
        "m.py",
        "class K:\n    def a(self):\n        self.b()\n\n    def b(self):\n        pass\n\n    @staticmethod\n    def s():\n        pass\n\ndef f():\n    K.s()\n",
    )]);
    assert!(has(&e, "Calls Resolved m.py#K.a -> m.py#K.b"), "{e:#?}");
    assert!(has(&e, "Calls Resolved m.py#f -> m.py#K.s"), "{e:#?}");
}

#[test]
fn stub_is_not_preferred_over_source() {
    let e = edges_of(&[
        ("m.py", "def f():\n    pass\n"),
        ("m.pyi", "def f() -> None: ...\n"),
        ("use.py", "from m import f\n"),
    ]);
    assert!(has(&e, "Imports Resolved use.py -> m.py"), "{e:#?}");
    assert!(!has(&e, "Imports Resolved use.py -> m.pyi"), "{e:#?}");
}

#[test]
fn pyproject_names_a_source_folder() {
    let files = [
        (
            "pyproject.toml",
            "[tool.setuptools.package-dir]\n\"\" = \"lib\"\n",
        ),
        ("lib/pk/__init__.py", ""),
        ("lib/pk/m.py", "def f():\n    pass\n"),
        ("app/use.py", "from pk.m import f\n"),
    ];
    let e = edges_of(&files);
    assert!(
        has(&e, "Imports Resolved app/use.py -> lib/pk/m.py"),
        "{e:#?}"
    );
}

fn edge_counts(out: &[FileEdges]) -> BTreeMap<(String, String), u64> {
    let mut m = BTreeMap::new();
    for e in out.iter().flat_map(|f| &f.edges) {
        *m.entry((format!("{:?}", e.kind), format!("{:?}", e.confidence)))
            .or_default() += 1;
    }
    m
}

/// `ATLAS_TEST_REPOS` must hold `django`
/// (`cargo run -p atlas-testrepos -- fetch django`). With
/// `ATLAS_PY_DUMP=<folder>`, every edge is written to
/// `<folder>/<name>.edges.txt`.
#[test]
#[ignore]
fn measure_on_test_repositories() {
    let Some(base) = std::env::var_os("ATLAS_TEST_REPOS") else {
        panic!("set ATLAS_TEST_REPOS");
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for name in ["django"] {
        let root = Path::new(&base).join(name);
        let l = load_disk(&root);
        let repo = l.repo(false);
        let t = Instant::now();
        let s = python::survey(&repo, &l.manifests);
        let survey_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut timings = Vec::new();
        let mut out = Vec::new();
        for th in [1, threads] {
            let t = Instant::now();
            out = resolve_all(&repo, &l.registry(), th);
            timings.push((th, t.elapsed().as_secs_f64() * 1e3));
        }
        let t = Instant::now();
        let base_out = resolve_all(&repo, &Registry::baseline(), threads);
        let base_ms = t.elapsed().as_secs_f64() * 1e3;
        if let Some(dir) = std::env::var_os("ATLAS_PY_DUMP") {
            let f = Path::new(&dir).join(format!("{name}.edges.txt"));
            std::fs::write(&f, render(&repo, &out)).expect("write edge dump");
        }
        let st = total_stats(&out);
        println!(
            "== {name}: {} Python files, parse {:.1} s",
            repo.files().len(),
            l.parse_secs
        );
        println!(
            "survey: {} packages, {} roots ({survey_ms:.1} ms): {:?}",
            s.packages,
            s.roots.len(),
            s.roots
        );
        for (th, ms) in timings {
            println!("resolve with the Python resolver: {ms:.1} ms on {th} threads");
        }
        println!("resolve baseline (no resolver): {base_ms:.1} ms on {threads} threads");
        print!("{st}");
        let i = st.imports.get(&Lang::Python).copied().unwrap_or_default();
        println!(
            "imports: {} records, {} edges, {} outside, {} not followed ({:.1}% to a file or outside)",
            i.seen,
            i.edges,
            i.outside,
            i.unresolved,
            100.0 * (i.seen - i.unresolved.min(i.seen)) as f64 / i.seen.max(1) as f64
        );
        for ((k, c), n) in edge_counts(&out) {
            println!("edges {k} {c}: {n}");
        }
        for ((k, c), n) in edge_counts(&base_out) {
            println!("baseline edges {k} {c}: {n}");
        }
    }
}

// Story #405: calls on values through written types. Each case has a
// negative: a method of the same name on another class must not become
// Resolved.

/// Two classes with a method `get`, in `m.py`.
const TWO_GETS: &str = "\
class A:
    def get(self):
        pass


class B:
    def get(self):
        pass


def make():
    pass
";

fn resolved(edges: &[String], from: &str, to: &str) -> bool {
    has(edges, &format!("Calls Resolved {from} -> {to}"))
}

/// Issue #585. The only calls into ListMixin at runtime are from typed,
/// imported and forward. The calls in fill operate on a builtin list.
#[test]
fn unique_method_names_on_unknown_receivers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/py_receivers");
    let l = load_disk(&root);
    let repo = l.repo(false);
    let edges = render(&repo, &resolve_all(&repo, &l.registry(), 1));
    let calls: Vec<_> = edges
        .lines()
        .filter(|line| line.contains(" -> mutable_list.py#ListMixin."))
        .collect();
    assert_eq!(
        calls,
        [
            "Calls Likely use.py#imported -> mutable_list.py#ListMixin.insert x1",
            "Calls Possible helpers.py#fill -> mutable_list.py#ListMixin.extend x1",
            "Calls Possible helpers.py#fill -> mutable_list.py#ListMixin.insert x1",
            "Calls Possible helpers.py#forward -> mutable_list.py#ListMixin.extend x1",
            "Calls Resolved use.py#typed -> mutable_list.py#ListMixin.extend x1",
        ]
    );
}

#[test]
fn unit_only_method_rule_leaves_other_name_matches_alone() {
    let e = edges_of(&[
        ("pyproject.toml", ""),
        (
            "model.py",
            "class QuerySet:
    def annotate(self):
        pass

    def order_by(self):
        pass

    def get(self):
        pass

    def discard(self):
        pass

    def strip(self):
        pass

def local(view):
    view.get()

def append():
    pass
",
        ),
        (
            "draw.py",
            "def draw(view):
    view.annotate()
    view.order_by()
    view.get()
    view.discard()
    view.strip()
    view.append()
",
        ),
    ]);
    for call in [
        "Calls Likely draw.py#draw -> model.py#QuerySet.annotate",
        "Calls Likely draw.py#draw -> model.py#QuerySet.order_by",
        "Calls Possible draw.py#draw -> model.py#QuerySet.get",
        "Calls Possible draw.py#draw -> model.py#QuerySet.discard",
        "Calls Possible draw.py#draw -> model.py#QuerySet.strip",
        "Calls Likely model.py#local -> model.py#QuerySet.get",
        "Calls Likely draw.py#draw -> model.py#append",
    ] {
        assert!(has(&e, call), "{e:#?}");
    }
}

#[test]
fn module_global_bound_once_is_typed_and_twice_is_not() {
    let e = edges_of(&[
        ("m.py", TWO_GETS),
        (
            "g.py",
            "from m import A, B\n\none = A()\ntwo = A()\ntwo = B()\n",
        ),
        (
            "u.py",
            "from g import one, two\n\ndef f():\n    one.get()\n\ndef h():\n    two.get()\n",
        ),
    ]);
    assert!(resolved(&e, "u.py#f", "m.py#A.get"), "{e:#?}");
    assert!(
        !e.iter().any(|l| l.starts_with("Calls Resolved u.py#h")),
        "{e:#?}"
    );
}

/// `u.py` calling into `m.py` ([`TWO_GETS`]): edges of function `h` only.
fn h_edges(u: &str) -> Vec<String> {
    edges_of(&[("m.py", TWO_GETS), ("u.py", u)])
        .into_iter()
        .filter(|l| l.contains(" u.py#h"))
        .collect()
}

fn only_a(u: &str) {
    let e = h_edges(u);
    assert!(resolved(&e, "u.py#h", "m.py#A.get"), "{u}\n{e:#?}");
    assert!(!resolved(&e, "u.py#h", "m.py#B.get"), "{u}\n{e:#?}");
}

fn neither(u: &str) {
    let e = h_edges(u);
    assert!(
        !e.iter()
            .any(|l| l.starts_with("Calls Resolved") && l.ends_with(".get")),
        "{u}\n{e:#?}"
    );
}

#[test]
fn annotated_parameters() {
    only_a("from m import A\n\ndef h(x: A):\n    x.get()\n");
    only_a("import m\n\ndef h(x: m.A):\n    x.get()\n");
    only_a("from m import A\n\ndef h(x: 'A' = None):\n    x.get()\n");
    only_a("from typing import Optional\nfrom m import A\n\ndef h(x: Optional[A]):\n    x.get()\n");
    only_a("from m import A\n\ndef h(x: A | None):\n    x.get()\n");
    // Negatives: no annotation, a union, `*args`.
    neither("def h(x):\n    x.get()\n");
    neither("from m import A, B\n\ndef h(x: A | B):\n    x.get()\n");
    neither("from m import A\n\ndef h(*x: A):\n    x.get()\n");
}

#[test]
fn annotated_and_constructed_locals() {
    only_a("from m import A\n\ndef h():\n    x: A = load()\n    x.get()\n");
    only_a("from m import A\n\ndef h():\n    x = A()\n    x.get()\n");
    only_a("import m\n\ndef h():\n    x = m.A()\n    x.get()\n");
    // Negatives: rebound before the call; bound twice in branches; a
    // lower-case factory; the type name shadowed by a local; the call before
    // the binding.
    neither("from m import A\n\ndef h(v):\n    x = A()\n    x = v\n    x.get()\n");
    neither(
        "from m import A, make\n\ndef h(c):\n    if c:\n        x = A()\n    else:\n        x = make()\n    x.get()\n",
    );
    neither("from m import make\n\ndef h():\n    x = make()\n    x.get()\n");
    neither("def h(f):\n    A = f()\n    x = A()\n    x.get()\n");
    neither("from m import A\n\ndef h(x):\n    x.get()\n    x = A()\n");
    // A for target or `with ... as` rebinds.
    neither("from m import A\n\ndef h(xs):\n    x = A()\n    for x in xs:\n        x.get()\n");
}

#[test]
fn self_cls_inheritance_and_mro() {
    let src = "\
class Base:
    def save(self):
        pass

    def shared(self):
        pass


class Mixin:
    def shared(self):
        pass


class C(Mixin, Base):
    def h(self):
        self.save()
        self.shared()

    @classmethod
    def k(cls):
        cls.save()


class D(C):
    def save(self):
        super().save()
        super(D, self).shared()
";
    let e = edges_of(&[("m.py", src)]);
    assert!(resolved(&e, "m.py#C.h", "m.py#Base.save"), "{e:#?}");
    assert!(resolved(&e, "m.py#C.h", "m.py#Mixin.shared"), "{e:#?}");
    assert!(!resolved(&e, "m.py#C.h", "m.py#Base.shared"), "{e:#?}");
    assert!(resolved(&e, "m.py#C.k", "m.py#Base.save"), "{e:#?}");
    assert!(resolved(&e, "m.py#D.save", "m.py#Base.save"), "{e:#?}");
    assert!(resolved(&e, "m.py#D.save", "m.py#Mixin.shared"), "{e:#?}");
    assert!(!resolved(&e, "m.py#D.save", "m.py#D.save"), "{e:#?}");
}

#[test]
fn unknown_base_before_the_match_gives_up() {
    let src = "\
import ext


class Base:
    def save(self):
        pass


class E(ext.Thing, Base):
    def h(self):
        self.save()


class F(Base, ext.Thing):
    def h(self):
        self.save()
";
    let e = edges_of(&[("m.py", src)]);
    assert!(!resolved(&e, "m.py#E.h", "m.py#Base.save"), "{e:#?}");
    assert!(resolved(&e, "m.py#F.h", "m.py#Base.save"), "{e:#?}");
}

#[test]
fn fields_in_init_and_class_body() {
    let src = "\
from m import A, B


class S:
    a_cls = A()
    b_ann: B

    def __init__(self, x: A, y):
        self.a = A()
        self.x = x
        self.y = y
        self.two = A()
        self.two = B()

    def h(self):
        self.a.get()
        self.x.get()
        S.a_cls.get()
        self.b_ann.get()
        self.y.get()
        self.two.get()
";
    let e = edges_of(&[("m.py", TWO_GETS), ("s.py", src)]);
    let at = |to: &str| {
        e.iter()
            .filter(|l| l.starts_with("Calls Resolved s.py#S.h -> ") && l.ends_with(to))
            .count()
    };
    assert_eq!(at("m.py#A.get"), 1, "{e:#?}");
    assert_eq!(at("m.py#B.get"), 1, "{e:#?}");
    // Four calls on A: one edge; `self.y` and `self.two` are untyped.
    let lines: Vec<&String> = e.iter().filter(|l| l.contains("s.py#S.h")).collect();
    assert_eq!(lines.len(), 2, "{e:#?}");
}

/// Issue #502: a field typed in `setUp`, `setUpTestData` (through `cls`)
/// or any other method gives calls through it a target, also from a
/// subclass; two methods that disagree, an untyped assignment in another
/// method, or a value with no known class leave it unknown, and a field a
/// subclass sets does not type the base class's.
#[test]
fn fields_set_in_set_up_and_other_methods() {
    let src = "\
from m import A, B, make


class Base:
    def setUp(self):
        self.a = A()
        self.two = A()
        self.reset = A()

    @classmethod
    def setUpTestData(cls):
        cls.b = B()

    def other(self):
        self.two = B()

    def close(self):
        self.reset = None
        self.made = make()

    def uses_sub(self):
        self.sub.get()


class T(Base):
    def setUp(self):
        self.sub = A()

    def test(self):
        self.a.get()
        self.b.get()
        self.two.get()
        self.reset.get()
        self.made.get()
";
    let e = edges_of(&[("m.py", TWO_GETS), ("t.py", src)]);
    assert!(resolved(&e, "t.py#T.test", "m.py#A.get"), "{e:#?}");
    assert!(resolved(&e, "t.py#T.test", "m.py#B.get"), "{e:#?}");
    // `self.two` (typed twice, disagreeing), `self.reset` (typed, then
    // untyped in another method) and `self.made` (no known class) are
    // unknown: no more Resolved edges.
    let lines: Vec<&String> = e
        .iter()
        .filter(|l| l.starts_with("Calls Resolved t.py#T.test"))
        .collect();
    assert_eq!(lines.len(), 2, "{e:#?}");
    // A field a subclass sets does not type the base class's field.
    assert!(
        !e.iter()
            .any(|l| l.starts_with("Calls Resolved t.py#Base.uses_sub")),
        "{e:#?}"
    );
}

#[test]
fn chains_through_return_annotations_and_constructors() {
    let src = "\
from m import A


def get_a() -> A:
    pass


def untyped():
    pass


def h():
    get_a().get()
    A().get()


def k():
    untyped().get()
";
    let e = edges_of(&[("m.py", TWO_GETS), ("c.py", src)]);
    assert!(resolved(&e, "c.py#h", "m.py#A.get"), "{e:#?}");
    assert!(!resolved(&e, "c.py#h", "m.py#B.get"), "{e:#?}");
    assert!(
        !e.iter()
            .any(|l| l.starts_with("Calls Resolved c.py#k") && l.ends_with(".get")),
        "{e:#?}"
    );
}

#[test]
fn name_that_leads_out_of_the_repository_still_imports_the_module() {
    let e = edges_of(&[
        ("pkg/__init__.py", ""),
        ("pkg/compat.py", "from json import dumps\n"),
        ("u.py", "from pkg.compat import dumps\n"),
    ]);
    assert!(has(&e, "Imports Resolved u.py -> pkg/compat.py"), "{e:#?}");
}

#[test]
fn module_global_through_an_alias_uses_the_defined_name() {
    let e = edges_of(&[
        ("m.py", TWO_GETS),
        ("g.py", "from m import A, B\n\none = A()\nc = B()\n"),
        ("u.py", "from g import one as c\n\ndef h():\n    c.get()\n"),
    ]);
    assert!(resolved(&e, "u.py#h", "m.py#A.get"), "{e:#?}");
    assert!(!resolved(&e, "u.py#h", "m.py#B.get"), "{e:#?}");
}

#[test]
fn an_outside_class_is_not_a_same_named_nested_class() {
    let src = "\
from ext import Serializer


class Outer:
    class Serializer:
        def save(self):
            pass


def h(s: Serializer):
    s.save()
";
    let e = edges_of(&[("u.py", src)]);
    assert!(
        !resolved(&e, "u.py#h", "u.py#Outer.Serializer.save"),
        "{e:#?}"
    );
}

#[test]
fn a_class_named_like_its_imported_base_inherits_from_it() {
    let e = edges_of(&[
        (
            "base.py",
            "class Field:\n    def clean(self):\n        pass\n",
        ),
        (
            "f.py",
            "from base import Field\n\n\nclass Field(Field):\n    def h(self):\n        self.clean()\n",
        ),
    ]);
    assert!(
        resolved(&e, "f.py#Field.h", "base.py#Field.clean"),
        "{e:#?}"
    );
}

/// Issue #461: a function nested in a method and assigned to an attribute
/// (django `BaseModelFormSet.save.save_m2m`) is no unique-name target for
/// calls elsewhere; a call inside its enclosing function still reaches it.
#[test]
fn a_nested_function_is_not_a_unique_fallback_target() {
    let forms = "\
class FormSet:
    def save(self, commit=True):
        def save_m2m():
            for form in self.forms:
                form.save_m2m()

        def run():
            save_m2m()

        self.save_m2m = save_m2m
        run()
";
    let admin = "\
import forms


def save_related(form):
    form.save_m2m()


class UserForm:
    def save(self):
        self.save_m2m()
";
    let e = edges_of(&[("forms.py", forms), ("admin.py", admin)]);
    assert!(
        !e.iter()
            .any(|l| l.ends_with("-> forms.py#FormSet.save.save_m2m")
                && !l.starts_with("Calls Resolved forms.py#FormSet.save.run ")),
        "{e:#?}"
    );
    assert!(
        resolved(
            &e,
            "forms.py#FormSet.save.run",
            "forms.py#FormSet.save.save_m2m"
        ),
        "{e:#?}"
    );

    // A nested function still makes the name ambiguous: the other match is
    // Possible, not Likely.
    let e = edges_of(&[
        ("a.py", "def view():\n    pass\n"),
        (
            "b.py",
            "def make():\n    def view():\n        pass\n    return view\n",
        ),
        ("c.py", "import a\nimport b\n\n\ndef h(v):\n    v.view()\n"),
    ]);
    assert!(has(&e, "Calls Possible c.py#h -> a.py#view"), "{e:#?}");
    assert!(
        !e.iter().any(|l| l.ends_with("-> b.py#make.view")),
        "{e:#?}"
    );
}
