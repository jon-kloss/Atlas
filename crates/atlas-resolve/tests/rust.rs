//! The Rust resolver on a fixture workspace parsed by `atlas-parse`, and
//! (ignored) measurements on the `ripgrep` and `tokio` test repositories.
//!
//! `ATLAS_BLESS=1 cargo test -p atlas-resolve --test rust` rewrites
//! `tests/fixtures/rust_ws/expected.edges.txt`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use atlas_core::{Confidence, EdgeKind, FileRefs, Lang, NodeId, NodeKind, RefKind, RepoPath};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileEdges, FileInput, Registry, Repo, SymbolIn, UnitIn, resolve_all, total_stats,
};
use atlas_resolve::lang::{self, Manifests, rust};
use atlas_walk::units::{discover_units, disk_reader};
use atlas_walk::{WalkOptions, walk};

/// A parsed folder, owned; [`Loaded::repo`] borrows it.
struct Loaded {
    files: Vec<(RepoPath, Option<NodeId>, Vec<SymbolIn>, FileRefs)>,
    units: Vec<(NodeId, RepoPath, String)>,
    manifests: Arc<Manifests>,
    parse_secs: f64,
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust_ws")
}

fn load(root: &Path) -> Loaded {
    let w = walk(&WalkOptions::new(root));
    let units = discover_units(&w.files, "repo", &disk_reader(root));
    let units: Vec<(NodeId, RepoPath, String)> = units
        .into_iter()
        .map(|u| (NodeId::derive(&u.root, "", NodeKind::Unit), u.root, u.name))
        .collect();
    let mut manifests = Manifests::new();
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let mut files = Vec::new();
    let t = Instant::now();
    for e in &w.files {
        let path = RepoPath::from_rel_os(&e.rel_path).expect("relative path");
        if path.file_name() == Some(b"Cargo.toml") {
            if let Ok(s) = std::fs::read_to_string(root.join(&e.rel_path)) {
                manifests.insert(path.clone(), s);
            }
            continue;
        }
        if e.lang != Lang::Rust || !e.parse {
            continue;
        }
        let bytes = std::fs::read(root.join(&e.rel_path)).expect("read source");
        let parsed = extract_file(&mut ctx, Lang::Rust, &bytes);
        let p = String::from_utf8_lossy(path.as_bytes()).into_owned();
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
        // The innermost unit holding the file.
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
        let mut files: Vec<FileInput> = self
            .files
            .iter()
            .map(|(p, u, s, r)| FileInput {
                file: NodeId::derive(p, "", NodeKind::File),
                path: p,
                lang: Lang::Rust,
                unit: *u,
                flags: Default::default(),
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
                manifest: "Cargo.toml",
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

/// Node names for printing: `path` or `path#qualified`.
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

/// Edges as text, one per line, sorted by name, then the stats.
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

#[test]
fn fixture_workspace_matches_expected_edges() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let got = render(&repo, &out);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust_ws/expected.edges.txt");
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(&path, &got).expect("write expected edges");
    }
    let want = std::fs::read_to_string(&path).expect("expected edges exist");
    assert_eq!(got, want, "run with ATLAS_BLESS=1 to rewrite");
}

/// Bug #496: the unique-name step matches a definition of the same unit
/// only when the file's crate can see it. An integration test does not see
/// its package's binary, nor a library its binary; a binary sees its
/// package's library.
#[test]
fn name_matches_stay_inside_what_the_crate_sees() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let got = render(&repo, &resolve_all(&repo, &l.registry(), 1));
    let edges_from = |src: &str| -> Vec<&str> {
        got.lines()
            .filter(|e| {
                e.split_whitespace()
                    .nth(2)
                    .is_some_and(|s| s.starts_with(src))
            })
            .collect()
    };
    let test = edges_from("app/tests/it.rs#names_of_the_binary");
    assert!(test.is_empty(), "{test:?}");
    let lib = edges_from("tools/src/lib.rs#calls_into_the_binary");
    assert!(lib.is_empty(), "{lib:?}");
    assert!(
        got.contains("Calls Likely tools/src/main.rs#main -> tools/src/lib.rs#Tool::run_tool x1"),
        "{got}"
    );
}

/// Bug #537: a method call (`rec.f()`) on a receiver of unknown type is
/// answered by name only by a method that may take `self`, never by a free
/// function or an associated function with no `self`; plain and path calls
/// keep theirs. Named like a std method, such a match is Possible unless the
/// receiver's type was found. A file two test crates declare as a module does not see
/// the items of one of them.
#[test]
fn method_calls_reach_methods_and_shared_modules_see_every_crate() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let got = render(&repo, &resolve_all(&repo, &l.registry(), 1));
    let from = |src: &str| -> Vec<&str> {
        got.lines()
            .filter(|e| e.split_whitespace().nth(2) == Some(src))
            .collect()
    };
    let caller = "core-lib/src/forms/caller.rs#forms";
    assert_eq!(
        from(caller),
        [
            format!("Calls Likely {caller} -> core-lib/src/forms.rs#Meter::reading x1"),
            format!("Calls Likely {caller} -> core-lib/src/forms.rs#Sampler::sample x1"),
            // The plain call `tally()`, not `rec.tally()` nor `.tally()`
            // after a chain.
            format!("Calls Likely {caller} -> core-lib/src/forms.rs#tally x1"),
            // `rec.len()`: named like a std method on a receiver of
            // unknown type.
            format!("Calls Possible {caller} -> core-lib/src/forms.rs#Meter::len x1"),
            // The path call `super::Meter::gauge()`, not `rec.gauge()`.
            format!("Calls Resolved {caller} -> core-lib/src/forms.rs#Meter::gauge x1"),
        ]
    );
    // The receiver's type is found (it has no `len`): Likely stays.
    assert_eq!(
        from("core-lib/src/forms/caller.rs#typed"),
        [
            "Calls Likely core-lib/src/forms/caller.rs#typed -> core-lib/src/forms.rs#Meter::len x1",
            "UsesType Resolved core-lib/src/forms/caller.rs#typed -> core-lib/src/forms.rs#Gauge x1",
        ]
    );
    // Declared by a library and its binary: the library's items only.
    assert_eq!(
        from("tools/src/both.rs#in_both"),
        ["Calls Likely tools/src/both.rs#in_both -> tools/src/lib.rs#t x1"]
    );
    let shared = from("app/tests/support/shared.rs#shared_helper");
    assert!(shared.is_empty(), "{shared:?}");
}

#[test]
fn every_non_root_file_has_a_mod_edge() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let n = names(&repo);
    let roots = [
        "app/src/main.rs",
        "app/src/bin/tool.rs",
        "app/tests/it.rs",
        "app/tests/first.rs",
        "app/tests/second.rs",
        "core-lib/src/lib.rs",
        "tools/src/lib.rs",
        "tools/src/main.rs",
    ];
    for f in repo.files() {
        let p = &n[&f.file];
        if roots.contains(&p.as_str()) {
            continue;
        }
        let inbound = out
            .iter()
            .flat_map(|x| &x.edges)
            .any(|e| e.dst == f.file && e.kind == EdgeKind::Imports);
        assert!(inbound, "{p} has no inbound Imports edge");
    }
}

/// Find the one edge from `src` to `dst` of `kind`.
fn edge(
    repo: &Repo,
    out: &[FileEdges],
    src: &str,
    dst: &str,
    kind: EdgeKind,
) -> Option<Confidence> {
    let n = names(repo);
    out.iter()
        .flat_map(|f| &f.edges)
        .find(|e| e.kind == kind && n[&e.src] == src && n[&e.dst] == dst)
        .map(|e| e.confidence)
}

#[test]
fn re_export_chain_glob_cycle_and_outside() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    // `use shapes_lib::Deep` goes lib.rs -> util.rs -> util/inner.rs.
    assert_eq!(
        edge(
            &repo,
            &out,
            "app/src/main.rs",
            "core-lib/src/util/inner.rs",
            EdgeKind::Imports
        ),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        edge(
            &repo,
            &out,
            "app/src/main.rs#main",
            "core-lib/src/util/inner.rs#Deep",
            EdgeKind::UsesType
        ),
        Some(Confidence::Resolved)
    );
    // Through the glob cycle a_b: found, and a missing name terminates.
    assert_eq!(
        edge(
            &repo,
            &out,
            "core-lib/src/lib.rs#probe",
            "core-lib/src/cycle_b.rs#in_b",
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    // A module declared inside a macro: inferred, Likely `mod` edge.
    assert_eq!(
        edge(
            &repo,
            &out,
            "core-lib/src/lib.rs",
            "core-lib/src/hidden.rs",
            EdgeKind::Imports
        ),
        Some(Confidence::Likely)
    );
    assert_eq!(
        edge(
            &repo,
            &out,
            "core-lib/src/lib.rs#probe",
            "core-lib/src/hidden.rs#found",
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    // A dependency is named by its `[lib] name`; a module a binary
    // declares is not inferred into the library of its package.
    assert_eq!(
        edge(
            &repo,
            &out,
            "app/src/bin/tool.rs#main",
            "tools/src/lib.rs#t",
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        edge(
            &repo,
            &out,
            "tools/src/main.rs",
            "tools/src/cmd.rs",
            EdgeKind::Imports
        ),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        edge(
            &repo,
            &out,
            "tools/src/lib.rs",
            "tools/src/cmd.rs",
            EdgeKind::Imports
        ),
        None
    );
    // `serde` and `std` leave the workspace: counted, no edge.
    let s = total_stats(&out);
    assert_eq!(s.imports[&Lang::Rust].outside, 2, "{s}");
    let calls = s.refs[&(Lang::Rust, RefKind::Call)];
    // Two more: the prelude's `Ok(..)` twice in `chains.rs`.
    assert_eq!(calls.outside, 4, "{s}");
}

#[test]
fn same_output_for_any_thread_count_and_input_order() {
    let l = load(&fixture());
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

#[test]
fn no_manifests_falls_back_to_conventions() {
    let mut l = load(&fixture());
    l.manifests = Arc::new(Manifests::new());
    let repo = l.repo(false);
    let s = rust::survey(&repo, &l.manifests);
    // Units from the walk: app, core-lib, tools (the root is a virtual
    // workspace).
    assert_eq!(s.packages, 3, "{s:?}");
    assert_eq!(s.files_outside_tree, 0, "{s:?}");
    let out = resolve_all(&repo, &l.registry(), 1);
    // Without the manifest the renamed dependency is unknown, the real name
    // still works.
    assert_eq!(
        edge(
            &repo,
            &out,
            "app/tests/it.rs",
            "core-lib/src/shapes/mod.rs",
            EdgeKind::Imports
        ),
        Some(Confidence::Resolved)
    );
}

#[test]
fn survey_of_the_fixture() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let s = rust::survey(&repo, &l.manifests);
    assert_eq!(s.packages, 3);
    // core-lib: lib; app: main, bin tool, tests it, first and second;
    // tools: lib, main.
    assert_eq!(s.crates, 8, "{s:?}");
    // `hidden.rs` is declared inside a macro; `made/unix.rs` by a `#[path]`
    // module (bug #395: it shadows the inline module `made::unix`).
    assert_eq!(s.inferred_files, 2);
    assert_eq!(s.files_outside_tree, 0);
}

/// One line per (kind, confidence) count, for the report.
fn edge_counts(out: &[FileEdges]) -> BTreeMap<(String, String), u64> {
    let mut m = BTreeMap::new();
    for e in out.iter().flat_map(|f| &f.edges) {
        *m.entry((format!("{:?}", e.kind), format!("{:?}", e.confidence)))
            .or_default() += 1;
    }
    m
}

/// `ATLAS_TEST_REPOS` must hold `ripgrep` and `tokio`
/// (`cargo run -p atlas-testrepos -- fetch ripgrep tokio`). With
/// `ATLAS_RUST_DUMP=<folder>`, every edge is written to
/// `<folder>/<name>.edges.txt`.
#[test]
#[ignore]
fn measure_on_test_repositories() {
    let Some(base) = std::env::var_os("ATLAS_TEST_REPOS") else {
        panic!("set ATLAS_TEST_REPOS");
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for name in ["ripgrep", "tokio"] {
        let root = Path::new(&base).join(name);
        let l = load(&root);
        let repo = l.repo(false);
        let t = Instant::now();
        let s = rust::survey(&repo, &l.manifests);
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
        if let Some(dir) = std::env::var_os("ATLAS_RUST_DUMP") {
            let f = Path::new(&dir).join(format!("{name}.edges.txt"));
            std::fs::write(&f, render(&repo, &out)).expect("write edge dump");
        }
        let st = total_stats(&out);
        println!(
            "== {name}: {} Rust files, parse {:.1} s",
            repo.files().len(),
            l.parse_secs
        );
        println!("survey: {s:?} ({survey_ms:.1} ms)");
        for (th, ms) in timings {
            println!("resolve with the Rust resolver: {ms:.1} ms on {th} threads");
        }
        println!("resolve baseline (no resolver): {base_ms:.1} ms on {threads} threads");
        print!("{st}");
        let i = st.imports.get(&Lang::Rust).copied().unwrap_or_default();
        let leaves = i.seen;
        println!(
            "imports: {} records, {} not followed ({:.1}% followed or outside)",
            leaves,
            i.unresolved,
            100.0 * (leaves - i.unresolved) as f64 / leaves.max(1) as f64
        );
        for ((k, c), n) in edge_counts(&out) {
            println!("edges {k} {c}: {n}");
        }
        for ((k, c), n) in edge_counts(&base_out) {
            println!("baseline edges {k} {c}: {n}");
        }
    }
}

/// Story #305: calls on values in `core-lib/src/receivers.rs`.
#[test]
fn receiver_cases() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let r = "core-lib/src/receivers.rs";
    let radius = "core-lib/src/shapes/circle.rs#Circle::radius";
    let area = "core-lib/src/shapes/mod.rs#Area::area";
    let circle_area = "core-lib/src/shapes/circle.rs#<Circle as Area>::area";
    let square_area = format!("{r}#<Square as Area>::area");
    let calls = |src: &str, dst: &str| edge(&repo, &out, src, dst, EdgeKind::Calls);
    let resolved = Some(Confidence::Resolved);
    let possible = Some(Confidence::Possible);
    // Parameter, annotated local, constructed local, `self` in an `impl`
    // in another file, a field of `self`, a trait default method.
    assert_eq!(calls(&format!("{r}#param"), radius), resolved);
    assert_eq!(calls(&format!("{r}#annotated"), radius), resolved);
    assert_eq!(
        calls(&format!("{r}#constructed"), &format!("{r}#Circle::twice")),
        resolved
    );
    assert_eq!(calls(&format!("{r}#Circle::twice"), radius), resolved);
    assert_eq!(
        calls(&format!("{r}#Holder::field_of_self"), radius),
        resolved
    );
    assert_eq!(
        calls(&format!("{r}#inherited"), &format!("{r}#Named::name")),
        resolved
    );
    // Through a trait (`&dyn`, a bound, a boxed field): the trait method,
    // and both implementations as Possible.
    for f in [
        "through_trait",
        "through_bound",
        "Holder::through_trait_field",
    ] {
        let src = format!("{r}#{f}");
        assert_eq!(calls(&src, area), resolved, "{f}");
        assert_eq!(calls(&src, circle_area), possible, "{f}");
        assert_eq!(calls(&src, &square_area), possible, "{f}");
    }
    // Bound twice by constructors, an unknown method on a known type, and a
    // name rebound by a loop: nothing Resolved, the fallbacks as before.
    let side = format!("{r}#Square::side");
    for f in ["bound_twice", "unknown_type", "shadowed"] {
        assert_eq!(
            calls(&format!("{r}#{f}"), &side),
            Some(Confidence::Likely),
            "{f}"
        );
    }
    assert_eq!(
        calls(&format!("{r}#shadowed"), radius),
        Some(Confidence::Likely)
    );
}

/// Bug #386: chained calls in `core-lib/src/chains.rs`.
#[test]
fn chain_cases() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let c = "core-lib/src/chains.rs";
    let calls = |src: &str, dst: &str| {
        edge(
            &repo,
            &out,
            &format!("{c}#{src}"),
            &format!("{c}#{dst}"),
            EdgeKind::Calls,
        )
    };
    let resolved = Some(Confidence::Resolved);
    // `&mut Self`, `&mut Builder`, `Self` and a plain type, from a local,
    // from a path call, after `?`, and past the qualifier cap as written.
    for (f, m) in [
        ("chain_on_local", "Builder::follow"),
        ("chain_on_local", "Builder::threads"),
        ("chain_on_local", "Walk::run"),
        ("chain_from_path", "Builder::hidden"),
        ("chain_from_path", "Builder::build"),
        ("chain_from_path", "Walk::run"),
        ("chain_through_try", "Walk::run"),
        ("long_chain", "Builder::follow"),
        ("long_chain", "Builder::threads"),
    ] {
        assert_eq!(calls(f, m), resolved, "{f} -> {m}");
    }
    let long = std::fs::read_to_string(fixture().join(c)).unwrap();
    let start = long.find("    b.depth(1 + 1").unwrap();
    let end = start + long[start..].find(".threads(4)").unwrap();
    assert!(end - start > atlas_core::refs::MAX_QUALIFIER_BYTES);
    // A trait return type: the trait method, implementations Possible.
    assert_eq!(
        edge(
            &repo,
            &out,
            &format!("{c}#chain_through_trait"),
            "core-lib/src/shapes/mod.rs#Area::area",
            EdgeKind::Calls
        ),
        resolved
    );
    assert_eq!(
        edge(
            &repo,
            &out,
            &format!("{c}#chain_through_trait"),
            "core-lib/src/receivers.rs#<Square as Area>::area",
            EdgeKind::Calls
        ),
        Some(Confidence::Possible)
    );
    // An `Option` without `?`: `.map` is not looked up on `Walk`.
    assert_eq!(calls("chain_on_option", "Builder::maybe"), resolved);
    // An untyped receiver: Possible inside the type, Likely elsewhere;
    // `self` Resolved.
    assert_eq!(
        calls("Args::untyped_receiver", "Args::jobs"),
        Some(Confidence::Possible)
    );
    assert_eq!(
        calls("untyped_elsewhere", "Args::jobs"),
        Some(Confidence::Likely)
    );
    assert_eq!(calls("Args::self_receiver", "Args::jobs"), resolved);
}

/// Bug #414: a `type` alias declared in a function body and used only as a
/// call's qualifier, and calls written `Trait::m(x)`.
#[test]
fn local_items_and_trait_paths() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let f = "core-lib/src/local_items.rs";
    let e = |from: &str, to: &str, k| edge(&repo, &out, &format!("{f}#{from}"), to, k);
    // `RenameOp::start(..)` uses the alias.
    assert_eq!(
        e(
            "local_alias",
            &format!("{f}#local_alias::RenameOp"),
            EdgeKind::UsesType
        ),
        Some(Confidence::Resolved)
    );
    // A trait declared in the body: its method, and its implementation for
    // a type with no symbol, at Possible.
    assert_eq!(
        e(
            "local_trait",
            &format!("{f}#local_trait::Probe::probe"),
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        e(
            "local_trait",
            &format!("{f}#local_trait::<u8 as Probe>::probe"),
            EdgeKind::Calls
        ),
        Some(Confidence::Possible)
    );
    // A workspace trait: never above Possible for an implementation.
    assert_eq!(
        e(
            "qualified_trait_call",
            "core-lib/src/shapes/mod.rs#Area::area",
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    for imp in [
        "core-lib/src/receivers.rs#<Square as Area>::area",
        "core-lib/src/receivers.rs#<Tri as Area>::area",
        "core-lib/src/shapes/circle.rs#<Circle as Area>::area",
    ] {
        assert_eq!(
            e("qualified_trait_call", imp, EdgeKind::Calls),
            Some(Confidence::Possible),
            "{imp}"
        );
    }
    // The inherent `Tri::area` is not an implementation of `Area`.
    assert_eq!(
        e(
            "qualified_trait_call",
            "core-lib/src/receivers.rs#Tri::area",
            EdgeKind::Calls
        ),
        None
    );
}

/// Bug #414 review: a trait declared in the body shadows an imported one,
/// and an `impl` that names another trait by path is not its
/// implementation.
#[test]
fn local_trait_shadows_and_paths() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let f = "core-lib/src/local_items.rs";
    let e = |to: &str| edge(&repo, &out, &format!("{f}#shadowed"), to, EdgeKind::Calls);
    assert_eq!(
        e(&format!("{f}#shadowed::Area::area")),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        e(&format!("{f}#shadowed::<u16 as Area>::area")),
        Some(Confidence::Possible)
    );
    assert_eq!(e("core-lib/src/shapes/mod.rs#Area::area"), None);
    assert_eq!(
        e(&format!(
            "{f}#shadowed::<Rename as crate::shapes::Area>::area"
        )),
        None
    );
}

/// Bug #548: `flags::parse()` where `flags` has `mod parse;` and re-exports
/// `parse::parse`: the `use` leaf passes through the name being looked up.
#[test]
fn reexport_through_a_child_module_of_the_same_name() {
    let l = load(&fixture());
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    let e = |to: &str| {
        edge(
            &repo,
            &out,
            "core-lib/src/lib.rs#run_flags",
            to,
            EdgeKind::Calls,
        )
    };
    assert_eq!(
        e("core-lib/src/flags/parse.rs#parse"),
        Some(Confidence::Resolved)
    );
    assert_eq!(e("core-lib/src/flags/config.rs#parse"), None);
    assert_eq!(e("core-lib/src/flags/parse.rs#Parser::parse"), None);
}
