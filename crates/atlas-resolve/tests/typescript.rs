//! The TypeScript and JavaScript resolver on a fixture monorepo parsed by
//! `atlas-parse`, and (ignored) a measurement on the `excalidraw` test
//! repository.
//!
//! `ATLAS_BLESS=1 cargo test -p atlas-resolve --test typescript` rewrites
//! `tests/fixtures/ts_mono/expected.edges.txt`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use atlas_core::{Confidence, EdgeKind, FileRefs, Lang, NodeId, NodeKind, RefKind, RepoPath};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileEdges, FileInput, Registry, Repo, SymbolIn, UnitIn, resolve_all, total_stats,
};
use atlas_resolve::lang::typescript::{self, Miss, Rule};
use atlas_resolve::lang::{self, Manifests};
use atlas_walk::units::{discover_units, disk_reader};
use atlas_walk::{WalkOptions, walk};

type FileRow = (RepoPath, Lang, Option<NodeId>, Vec<SymbolIn>, FileRefs);

/// A walked folder, owned; [`Loaded::repo`] borrows it. Every walked file
/// is in the repository (assets and JSON are import targets); only
/// TypeScript and JavaScript files are parsed.
struct Loaded {
    files: Vec<FileRow>,
    units: Vec<(NodeId, RepoPath, String, String)>,
    manifests: Arc<Manifests>,
    parse_secs: f64,
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts_mono")
}

/// A manifest the TypeScript resolver reads.
fn is_manifest(name: &[u8]) -> bool {
    name == b"package.json"
        || ((name.starts_with(b"tsconfig") || name.starts_with(b"jsconfig"))
            && name.ends_with(b".json"))
}

fn load(root: &Path) -> Loaded {
    let w = walk(&WalkOptions::new(root));
    let units = discover_units(&w.files, "repo", &disk_reader(root));
    let units: Vec<(NodeId, RepoPath, String, String)> = units
        .into_iter()
        .map(|u| {
            let manifest = format!("{:?}", u.manifest);
            (
                NodeId::derive(&u.root, "", NodeKind::Unit),
                u.root,
                manifest,
                u.name,
            )
        })
        .collect();
    let mut manifests = Manifests::new();
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let mut files = Vec::new();
    let t = Instant::now();
    for e in &w.files {
        let path = RepoPath::from_rel_os(&e.rel_path).expect("relative path");
        if path.file_name().is_some_and(is_manifest)
            && let Ok(s) = std::fs::read_to_string(root.join(&e.rel_path))
        {
            manifests.insert(path.clone(), s);
        }
        let js = matches!(e.lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript);
        let (symbols, refs) = if js && e.parse {
            let bytes = std::fs::read(root.join(&e.rel_path)).expect("read source");
            let parsed = extract_file(&mut ctx, e.lang, &bytes);
            let symbols = parsed
                .symbols
                .iter()
                .map(|s| SymbolIn {
                    id: if s.ordinal == 0 {
                        NodeId::derive(&path, &s.qualified, NodeKind::Symbol)
                    } else {
                        NodeId::derive_salted(
                            &path,
                            &s.qualified,
                            NodeKind::Symbol,
                            s.ordinal.into(),
                        )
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
            (symbols, parsed.refs)
        } else {
            (Vec::new(), FileRefs::default())
        };
        let p = String::from_utf8_lossy(path.as_bytes()).into_owned();
        // The innermost unit holding the file.
        let unit = units
            .iter()
            .filter(|(_, r, _, _)| {
                let r = String::from_utf8_lossy(r.as_bytes()).into_owned();
                r.is_empty() || p.starts_with(&format!("{r}/"))
            })
            .max_by_key(|(_, r, _, _)| r.as_bytes().len())
            .map(|u| u.0);
        files.push((path, e.lang, unit, symbols, refs));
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
            .map(|(p, l, u, s, r)| FileInput {
                file: NodeId::derive(p, "", NodeKind::File),
                path: p,
                lang: *l,
                unit: *u,
                flags: Default::default(),
                symbols: s,
                refs: r,
            })
            .collect();
        let mut units: Vec<UnitIn> = self
            .units
            .iter()
            .map(|(id, root, kind, name)| UnitIn {
                id: *id,
                root,
                manifest: if kind == "PackageJson" {
                    "package.json"
                } else {
                    kind
                },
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

fn run(l: &Loaded) -> (Repo<'_>, Vec<FileEdges>) {
    let repo = l.repo(false);
    let out = resolve_all(&repo, &l.registry(), 1);
    (repo, out)
}

/// The confidence of the one edge from `src` to `dst` of `kind`.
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

const MAIN: &str = "packages/app/src/main.tsx";
const APP: &str = "packages/app/src/main.tsx#App";

#[test]
fn fixture_monorepo_matches_expected_edges() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let got = render(&repo, &out);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ts_mono/expected.edges.txt");
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(&path, &got).expect("write expected edges");
    }
    let want = std::fs::read_to_string(&path).expect("expected edges exist");
    assert_eq!(got, want, "run with ATLAS_BLESS=1 to rewrite");
}

const RECV: &str = "packages/core/src/receivers";

#[test]
fn receiver_types_resolve_method_calls() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let call = |s: &str, d: &str| {
        edge(
            &repo,
            &out,
            &format!("{RECV}/{s}"),
            &format!("{RECV}/{d}"),
            EdgeKind::Calls,
        )
    };
    let r = Some(Confidence::Resolved);
    // Fields, parameters, `T | null`, `new` locals, `extends`, interface
    // dispatch and the return type after it, a chain through a method's
    // return annotation, a top-level `new`, JavaScript `new` and `this`.
    assert_eq!(call("service.ts#Service.run", "store.ts#Store.get"), r);
    assert_eq!(call("service.ts#Service.run", "store.ts#Store.put"), r);
    assert_eq!(call("service.ts#Service.run", "store.ts#Base.hello"), r);
    assert_eq!(call("service.ts#Service.run", "store.ts#Repo.find"), r);
    assert_eq!(
        call("service.ts#Service.run", "store.ts#SqlRepo.find"),
        Some(Confidence::Possible)
    );
    assert_eq!(call("service.ts#Service.run", "store.ts#Item.name"), r);
    assert_eq!(call("service.ts#Service.chain", "store.ts#Store.put"), r);
    assert_eq!(call("store.ts#Derived.run", "store.ts#Base.hello"), r);
    assert_eq!(call("service.ts#top", "store.ts#Store.put"), r);
    assert_eq!(call("service.ts#early", "store.ts#Store.get"), r);
    assert_eq!(call("service.ts#Service.hidden", "store.ts#Store.put"), r);
    // `this` before and after a function expression in a method.
    assert_eq!(call("service.ts#Service.nested", "store.ts#Store.put"), r);
    assert_eq!(call("service.ts#Service.nested", "store.ts#Store.get"), r);
    assert_eq!(call("legacy.js#Legacy.go", "store.ts#Store.put"), r);
    assert_eq!(call("legacy.js#Legacy.go", "legacy.js#Legacy.again"), r);
    // Negatives: a union of two types and an untyped callback parameter
    // stay with the fallbacks (Possible, beside the unrelated class).
    assert_eq!(
        call("service.ts#Service.run", "store.ts#Other.get"),
        Some(Confidence::Possible)
    );
    assert_eq!(
        call("service.ts#Service.shadow", "store.ts#Store.get"),
        Some(Confidence::Possible)
    );
    // A function-typed parameter is called as a value: no edge, also when
    // it shadows an imported function; a callback's parameter of that name
    // does not hide the import after the callback.
    assert_eq!(call("service.ts#apply", "store.ts#Other.pop"), None);
    assert_eq!(call("use.ts#shadowed", "service.ts#apply"), None);
    assert_eq!(call("use.ts#afterCallback", "service.ts#apply"), r);
}

#[test]
fn barrel_imports_reach_defining_files() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let imp = |s: &str, d: &str| {
        edge(
            &repo,
            &out,
            &format!("{RECV}/{s}"),
            &format!("{RECV}/{d}"),
            EdgeKind::Imports,
        )
    };
    let r = Some(Confidence::Resolved);
    assert_eq!(imp("use.ts", "index.ts"), r);
    // Named re-export, `export *`, and `export { Svc }` of a default import.
    assert_eq!(imp("use.ts", "store.ts"), r);
    assert_eq!(imp("use.ts", "service.ts"), r);
    assert_eq!(imp("use.ts", "service_default.ts"), r);
    // Through a package mapped back from a build output: Likely as the
    // package entry is.
    assert_eq!(
        edge(
            &repo,
            &out,
            MAIN,
            "packages/core/src/math/add.ts",
            EdgeKind::Imports
        ),
        Some(Confidence::Likely)
    );
}

#[test]
fn relative_specifiers_extensions_and_index_files() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let imp = |s: &str, d: &str| edge(&repo, &out, s, d, EdgeKind::Imports);
    // `./math` is a folder: its `index.ts`.
    assert_eq!(
        imp(
            "packages/core/src/index.ts",
            "packages/core/src/math/index.ts"
        ),
        Some(Confidence::Resolved)
    );
    // `./add.js` names `add.ts` (TypeScript ESM style).
    assert_eq!(
        imp(
            "packages/core/src/math/index.ts",
            "packages/core/src/math/add.ts"
        ),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        imp(
            "packages/core/src/math/mul.ts",
            "packages/core/src/math/add.ts"
        ),
        Some(Confidence::Resolved)
    );
    // A TSX component by default import, and a CommonJS `require`.
    assert_eq!(
        imp(MAIN, "packages/app/src/Button.tsx"),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        imp(MAIN, "packages/app/src/legacy.js"),
        Some(Confidence::Resolved)
    );
}

#[test]
fn paths_base_url_and_extends() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let imp = |s: &str, d: &str| edge(&repo, &out, s, d, EdgeKind::Imports);
    // `@shared/*` has two targets; the first (`gen/*`) does not exist.
    // The base config is reached through `extends` without `.json`.
    assert_eq!(
        imp("packages/core/src/greet.ts", "packages/shared/tag.ts"),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        imp(
            "packages/core/src/greet.ts",
            "packages/core/src/math/mul.ts"
        ),
        Some(Confidence::Resolved)
    );
    // The app's own `paths` and `baseUrl` replace the base's.
    assert_eq!(
        imp(MAIN, "packages/app/src/config.ts"),
        Some(Confidence::Resolved)
    );
    assert_eq!(
        imp(MAIN, "packages/app/src/utils/strings.ts"),
        Some(Confidence::Resolved)
    );
    // A malformed config is skipped: the app's config governs below it.
    assert_eq!(
        imp(
            "packages/app/src/broken/probe.ts",
            "packages/app/src/config.ts"
        ),
        Some(Confidence::Resolved)
    );
    let s = typescript::survey(&repo, &l.manifests);
    assert_eq!(s.configs.malformed, 1, "{s:?}");
    assert_eq!(s.configs.extends_followed, 3, "{s:?}");
}

#[test]
fn package_exports_main_and_map_back() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let imp = |s: &str, d: &str| edge(&repo, &out, s, d, EdgeKind::Imports);
    // `.` points into `dist/`, mapped back to `src/`: Likely.
    assert_eq!(
        imp(MAIN, "packages/core/src/index.ts"),
        Some(Confidence::Likely)
    );
    // An exact `exports` subpath.
    assert_eq!(
        imp(MAIN, "packages/core/src/math/index.ts"),
        Some(Confidence::Resolved)
    );
    // An `exports` subpath pattern into `dist/`, mapped back.
    assert_eq!(
        imp(MAIN, "packages/core/src/feat/flag.ts"),
        Some(Confidence::Likely)
    );
    let s = typescript::survey(&repo, &l.manifests);
    assert_eq!(s.unresolved.get(&Miss::Package), Some(&1), "{s:?}");
    assert_eq!(s.by_rule.get(&Rule::PackageMapped), Some(&2), "{s:?}");
}

#[test]
fn bindings_follow_re_export_chains_to_definitions() {
    let l = load(&fixture());
    let (repo, out) = run(&l);
    let call = |d: &str| edge(&repo, &out, APP, d, EdgeKind::Calls);
    // main -> @mono/core (index.ts) -> math/index.ts -> add.ts: 3 steps.
    assert_eq!(
        call("packages/core/src/math/add.ts#add"),
        Some(Confidence::Resolved)
    );
    // Through `export *`.
    assert_eq!(
        call("packages/core/src/math/mul.ts#mul"),
        Some(Confidence::Resolved)
    );
    // A renamed re-export.
    assert_eq!(
        call("packages/core/src/greet.ts#greet"),
        Some(Confidence::Resolved)
    );
    // `export { default as Widget }`, then a static method.
    assert_eq!(
        call("packages/core/src/widget.ts#Widget.create"),
        Some(Confidence::Resolved)
    );
    // A namespace re-export through a re-export cycle.
    assert_eq!(
        call("packages/core/src/cycle_a.ts#fromA"),
        Some(Confidence::Resolved)
    );
    // CommonJS: a namespace `require` and a destructured one.
    assert_eq!(
        call("packages/app/src/legacy.js#pad"),
        Some(Confidence::Resolved)
    );
    // A default-exported TSX component: by name, Likely.
    assert_eq!(
        call("packages/app/src/Button.tsx#Button"),
        Some(Confidence::Likely)
    );
    // An import is not hidden by a method of the same name.
    assert_eq!(
        edge(
            &repo,
            &out,
            "packages/app/src/main.tsx#Report.loadConfig",
            "packages/app/src/config.ts#loadConfig",
            EdgeKind::Calls
        ),
        Some(Confidence::Resolved)
    );
    // A static method wins over a top-level function of the same name.
    assert_eq!(call("packages/core/src/widget.ts#create"), None);
    // Through `paths` and `baseUrl`.
    assert_eq!(
        call("packages/app/src/utils/strings.ts#trim"),
        Some(Confidence::Resolved)
    );
}

#[test]
fn outside_assets_and_unresolved_are_counted() {
    let l = load(&fixture());
    let (_repo, out) = run(&l);
    let s = total_stats(&out);
    let ts = s.imports[&Lang::Tsx];
    // `react`, `node:fs`.
    assert_eq!(ts.outside, 2, "{s}");
    // `./styles.css`, `./logo.svg`.
    assert_eq!(ts.assets, 2, "{s}");
    // `@mono/core/not-exported`, `@/aliased`.
    assert_eq!(ts.unresolved, 2, "{s}");
    let calls = s.refs[&(Lang::Tsx, RefKind::Call)];
    // `readFileSync`, `console.log`.
    assert_eq!(calls.outside, 2, "{s}");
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
fn no_manifests_still_resolves_relative_imports() {
    let mut l = load(&fixture());
    l.manifests = Arc::new(Manifests::new());
    let (repo, out) = run(&l);
    let imp = |s: &str, d: &str| edge(&repo, &out, s, d, EdgeKind::Imports);
    assert_eq!(
        imp(
            "packages/core/src/index.ts",
            "packages/core/src/math/index.ts"
        ),
        Some(Confidence::Resolved)
    );
    // No configs: the alias is not followed.
    assert_eq!(imp(MAIN, "packages/app/src/config.ts"), None);
    // Packages still come from the units, by name, with no entry fields:
    // `index` in the package folder is not there, so not followed.
    let s = typescript::survey(&repo, &l.manifests);
    assert_eq!(s.configs.read, 0);
    assert!(s.packages >= 2, "{s:?}");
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

/// `ATLAS_TEST_REPOS` must hold `excalidraw`
/// (`cargo run -p atlas-testrepos -- fetch excalidraw`). With
/// `ATLAS_TS_DUMP=<folder>`, every edge is written to
/// `<folder>/excalidraw.edges.txt`.
#[test]
#[ignore]
fn measure_on_test_repositories() {
    let Some(base) = std::env::var_os("ATLAS_TEST_REPOS") else {
        panic!("set ATLAS_TEST_REPOS");
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for name in ["excalidraw"] {
        let root = Path::new(&base).join(name);
        let l = load(&root);
        let repo = l.repo(false);
        let t = Instant::now();
        let s = typescript::survey(&repo, &l.manifests);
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
        if let Some(dir) = std::env::var_os("ATLAS_TS_DUMP") {
            let f = Path::new(&dir).join(format!("{name}.edges.txt"));
            std::fs::write(&f, render(&repo, &out)).expect("write edge dump");
        }
        let st = total_stats(&out);
        println!(
            "== {name}: {} files, {} TypeScript or JavaScript, parse {:.1} s",
            repo.files().len(),
            s.files,
            l.parse_secs
        );
        println!(
            "configs: {:?}; packages {} ({} malformed); survey {survey_ms:.1} ms",
            s.configs, s.packages, s.packages_malformed
        );
        let pct = |n: u64| 100.0 * n as f64 / s.imports.max(1) as f64;
        println!(
            "import records: {}, to a file {} ({:.1}%), outside {} ({:.1}%), assets {} ({:.1}%)",
            s.imports,
            s.resolved(),
            pct(s.resolved()),
            s.outside,
            pct(s.outside),
            s.assets,
            pct(s.assets)
        );
        for (r, n) in &s.by_rule {
            println!("  rule {r:?}: {n} ({:.1}%)", pct(*n));
        }
        for (m, n) in &s.unresolved {
            println!("  unresolved {m:?}: {n} ({:.1}%)", pct(*n));
        }
        for (th, ms) in timings {
            println!("resolve with the resolvers: {ms:.1} ms on {th} threads");
        }
        println!("resolve baseline (no resolver): {base_ms:.1} ms on {threads} threads");
        print!("{st}");
        for ((k, c), n) in edge_counts(&out) {
            println!("edges {k} {c}: {n}");
        }
        for ((k, c), n) in edge_counts(&base_out) {
            println!("baseline edges {k} {c}: {n}");
        }
    }
}
