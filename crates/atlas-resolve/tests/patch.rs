//! Patching the symbol table and the language resolvers' states after a
//! file changes (story #416): seeded edits on the fixtures (and, ignored,
//! on the test repositories), each patched state compared with one
//! prepared afresh, and every file resolved on both.
//!
//! The edits change one to three files at a time without adding, removing
//! or moving files (the patch's contract): lines spliced from another file
//! of the language, a file cut to half, a function added, a symbol renamed
//! through the file, a line deleted or doubled, an import copied in, an
//! inline module added.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_core::{FileRefs, Lang, NodeId, NodeKind, RepoPath};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileIdx, FileInput, Registry, Repo, StateUpdate, SymbolIn, SymbolTable, UnitIn, resolve_file,
};
use atlas_resolve::lang::{self, Manifests};
use atlas_walk::units::{ManifestKind, discover_units, disk_reader};
use atlas_walk::{WalkOptions, walk};

/// One source file: its text and what the parser gives for it.
struct Src {
    path: RepoPath,
    lang: Lang,
    unit: Option<NodeId>,
    text: String,
    symbols: Vec<SymbolIn>,
    refs: FileRefs,
}

struct Loaded {
    files: Vec<Src>,
    units: Vec<(NodeId, RepoPath, String, String)>,
    manifests: Arc<Manifests>,
}

fn is_manifest(name: &[u8]) -> bool {
    name == b"Cargo.toml"
        || name == b"package.json"
        || name == b"pyproject.toml"
        || ((name.starts_with(b"tsconfig") || name.starts_with(b"jsconfig"))
            && name.ends_with(b".json"))
}

fn manifest_name(k: ManifestKind) -> &'static str {
    match k {
        ManifestKind::CargoToml => "Cargo.toml",
        ManifestKind::PackageJson => "package.json",
        ManifestKind::PyProject => "pyproject.toml",
        ManifestKind::SetupPy => "setup.py",
        _ => "",
    }
}

fn is_source(l: Lang) -> bool {
    matches!(
        l,
        Lang::Rust | Lang::Python | Lang::TypeScript | Lang::Tsx | Lang::JavaScript
    )
}

/// The parse of `text` as the resolver reads it.
fn extract(
    ctx: &mut ThreadCtx,
    lang: Lang,
    path: &RepoPath,
    text: &str,
) -> (Vec<SymbolIn>, FileRefs) {
    let parsed = extract_file(ctx, lang, text.as_bytes());
    let symbols = parsed
        .symbols
        .iter()
        .map(|s| SymbolIn {
            id: if s.ordinal == 0 {
                NodeId::derive(path, &s.qualified, NodeKind::Symbol)
            } else {
                NodeId::derive_salted(path, &s.qualified, NodeKind::Symbol, s.ordinal.into())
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
}

fn load(root: &Path, ctx: &mut ThreadCtx, max_files: usize) -> Loaded {
    let w = walk(&WalkOptions::new(root));
    let units: Vec<(NodeId, RepoPath, String, String)> =
        discover_units(&w.files, "repo", &disk_reader(root))
            .into_iter()
            .map(|u| {
                (
                    NodeId::derive(&u.root, "", NodeKind::Unit),
                    u.root,
                    manifest_name(u.manifest).to_owned(),
                    u.name,
                )
            })
            .collect();
    let mut manifests = Manifests::new();
    let mut files = Vec::new();
    for e in &w.files {
        let path = RepoPath::from_rel_os(&e.rel_path).expect("relative path");
        if path.file_name().is_some_and(is_manifest)
            && let Ok(s) = std::fs::read_to_string(root.join(&e.rel_path))
        {
            manifests.insert(path.clone(), s);
            continue;
        }
        if !is_source(e.lang) || !e.parse || files.len() >= max_files {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(&e.rel_path)) else {
            continue;
        };
        let p = String::from_utf8_lossy(path.as_bytes()).into_owned();
        let unit = units
            .iter()
            .filter(|(_, r, _, _)| {
                let r = String::from_utf8_lossy(r.as_bytes()).into_owned();
                r.is_empty() || p.starts_with(&format!("{r}/"))
            })
            .max_by_key(|(_, r, _, _)| r.as_bytes().len())
            .map(|u| u.0);
        let (symbols, refs) = extract(ctx, e.lang, &path, &text);
        files.push(Src {
            path,
            lang: e.lang,
            unit,
            text,
            symbols,
            refs,
        });
    }
    Loaded {
        files,
        units,
        manifests: Arc::new(manifests),
    }
}

fn repo<'a>(files: &'a [Src], units: &'a [(NodeId, RepoPath, String, String)]) -> Repo<'a> {
    let inputs = files
        .iter()
        .map(|f| FileInput {
            file: NodeId::derive(&f.path, "", NodeKind::File),
            path: &f.path,
            lang: f.lang,
            unit: f.unit,
            flags: Default::default(),
            symbols: &f.symbols,
            refs: &f.refs,
        })
        .collect();
    let units = units
        .iter()
        .map(|(id, root, manifest, name)| UnitIn {
            id: *id,
            root,
            manifest,
            name,
        })
        .collect();
    Repo::new(inputs, units).expect("repo")
}

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n.max(1) as u64) as usize
    }
}

fn family(l: Lang) -> u8 {
    match l {
        Lang::Rust => 0,
        Lang::Python => 1,
        _ => 2,
    }
}

/// A new text for file `i`: one seeded edit.
fn edit(rng: &mut Lcg, files: &[Src], i: usize, k: usize) -> String {
    let f = &files[i];
    let lines: Vec<&str> = f.text.lines().collect();
    let same: Vec<&Src> = files
        .iter()
        .filter(|g| family(g.lang) == family(f.lang))
        .collect();
    let donor = same[rng.below(same.len())];
    let join = |v: Vec<&str>| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    match rng.below(9) {
        0 => {
            let at = rng.below(donor.text.lines().count().max(1));
            let take: Vec<&str> = donor.text.lines().skip(at).take(20).collect();
            format!("{}\n{}", f.text, join(take))
        }
        1 => join(lines[..lines.len() / 2].to_vec()),
        2 => {
            let add = match f.lang {
                Lang::Rust => format!("\npub fn zz{k}() -> u32 {{\n    1\n}}\n"),
                Lang::Python => format!("\ndef zz{k}():\n    return 1\n"),
                _ => format!("\nexport function zz{k}() {{\n  return 1;\n}}\n"),
            };
            format!("{}{add}", f.text)
        }
        3 if !f.symbols.is_empty() => {
            let name = &f.symbols[rng.below(f.symbols.len())].name;
            if name.is_empty() || !name.chars().all(|c| c == '_' || c.is_alphanumeric()) {
                return f.text.clone();
            }
            f.text.replace(name.as_str(), &format!("{name}_r{k}"))
        }
        4 if !lines.is_empty() => {
            let mut v = lines.clone();
            v.remove(rng.below(v.len()));
            join(v)
        }
        5 if !lines.is_empty() => {
            let mut v = lines.clone();
            let at = rng.below(v.len());
            v.insert(at, lines[at]);
            join(v)
        }
        6 => {
            let imports: Vec<&str> = donor
                .text
                .lines()
                .filter(|l| {
                    let l = l.trim_start();
                    l.starts_with("use ")
                        || l.starts_with("pub use ")
                        || l.starts_with("import ")
                        || l.starts_with("from ")
                        || l.starts_with("mod ")
                        || l.starts_with("pub mod ")
                        || l.starts_with("export ")
                })
                .collect();
            if imports.is_empty() {
                return f.text.clone();
            }
            let line = imports[rng.below(imports.len())];
            format!("{line}\n{}", f.text)
        }
        7 if f.lang == Lang::Rust => format!(
            "{}\nmod zm{k} {{\n    pub fn q{k}() -> u32 {{\n        super::zz{k}()\n    }}\n}}\n",
            f.text
        ),
        _ => {
            // Lines added inside the file: a body save.
            let mut v = lines.clone();
            let at = rng.below(v.len() + 1);
            v.insert(at, "");
            join(v)
        }
    }
}

#[derive(Default, Debug)]
struct Tally {
    steps: usize,
    states: StateUpdate,
    rust_updated: usize,
}

/// `steps` seeded batches of edits on `l`; every patched table and state
/// must equal a fresh one, and every file resolve the same on both.
fn run(mut l: Loaded, ctx: &mut ThreadCtx, seed: u64, steps: usize, resolve_all: bool) -> Tally {
    let mut registry = Registry::baseline();
    for r in lang::all(Arc::clone(&l.manifests)) {
        registry.register(r);
    }
    let mut rng = Lcg(seed);
    let mut tally = Tally::default();
    let (mut table, mut states) = {
        let r = repo(&l.files, &l.units);
        (SymbolTable::build(&r), registry.states(&r))
    };
    let n = l.files.len();
    assert!(n > 1, "fixture has source files");
    for step in 0..steps {
        let mut changed: Vec<usize> = (0..1 + rng.below(3)).map(|_| rng.below(n)).collect();
        changed.sort_unstable();
        changed.dedup();
        let mut new_files: Vec<Src> = Vec::with_capacity(n);
        for (i, f) in l.files.iter().enumerate() {
            let (text, symbols, refs) = if changed.binary_search(&i).is_ok() {
                let text = edit(&mut rng, &l.files, i, step);
                let (s, r) = extract(ctx, f.lang, &f.path, &text);
                (text, s, r)
            } else {
                (f.text.clone(), f.symbols.clone(), f.refs.clone())
            };
            new_files.push(Src {
                path: f.path.clone(),
                lang: f.lang,
                unit: f.unit,
                text,
                symbols,
                refs,
            });
        }
        let idx: Vec<FileIdx> = changed.iter().map(|&i| i as FileIdx).collect();
        {
            let old = repo(&l.files, &l.units);
            let new = repo(&new_files, &l.units);
            // The loader's order is the walk's; the repository's is by path.
            assert!(
                old.files()
                    .iter()
                    .zip(&l.files)
                    .all(|(a, b)| a.path == &b.path)
            );
            table.patch(&old, &new, &idx);
            let up = states.update(&registry, &old, &new, &idx);
            tally.states.kept += up.kept;
            tally.states.updated += up.updated;
            tally.states.rebuilt += up.rebuilt;
            if up.updated > 0 && changed.iter().any(|&i| l.files[i].lang == Lang::Rust) {
                tally.rust_updated += 1;
            }
            let fresh_table = SymbolTable::build(&new);
            let fresh = registry.states(&new);
            let what = || {
                let paths: Vec<String> = changed
                    .iter()
                    .map(|&i| String::from_utf8_lossy(l.files[i].path.as_bytes()).into_owned())
                    .collect();
                format!("step {step}, files {paths:?}, {up:?}")
            };
            assert!(table.same(&fresh_table), "table: {}", what());
            assert!(states.same(&fresh), "states: {}", what());
            // Every file (or the changed ones and a sample) resolves the
            // same on both.
            let a = states.view(&registry, &new);
            let b = fresh.view(&registry, &new);
            for fi in 0..n as FileIdx {
                if !resolve_all
                    && changed.binary_search(&(fi as usize)).is_err()
                    && rng.below(8) != 0
                {
                    continue;
                }
                let x = resolve_file(&new, &table, &a, fi);
                let y = resolve_file(&new, &fresh_table, &b, fi);
                assert_eq!(x.edges, y.edges, "edges of file {fi}: {}", what());
                assert_eq!(x.sites, y.sites, "sites of file {fi}: {}", what());
            }
        }
        l.files = new_files;
        tally.steps += 1;
    }
    tally
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn seeded_edits_patch_like_a_fresh_build_on_the_fixtures() {
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    for (name, seed) in [
        ("rust_ws", 0x416_0001),
        ("py_pkg", 0x416_0002),
        ("ts_mono", 0x416_0003),
    ] {
        let l = load(&fixture(name), &mut ctx, usize::MAX);
        let t = run(l, &mut ctx, seed, 150, true);
        eprintln!("{name}: {t:?}");
        assert_eq!(t.steps, 150);
        if name == "rust_ws" {
            // Most Rust edits keep each file's place in the module tree.
            assert!(t.rust_updated > 50, "{name}: {t:?}");
        }
    }
}

/// The same on the test repositories (`ATLAS_TEST_REPOS`; `ATLAS_PATCH_REPOS`,
/// default `ripgrep,tokio,django,excalidraw`; `ATLAS_PATCH_STEPS`, default
/// 200). The changed files and a sample of the others are resolved.
#[test]
#[ignore]
fn seeded_edits_patch_like_a_fresh_build_on_test_repositories() {
    let Ok(dir) = std::env::var("ATLAS_TEST_REPOS") else {
        eprintln!("ATLAS_TEST_REPOS not set; skipped");
        return;
    };
    let names = std::env::var("ATLAS_PATCH_REPOS")
        .unwrap_or_else(|_| "ripgrep,tokio,django,excalidraw".into());
    let steps: usize = std::env::var("ATLAS_PATCH_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    for (i, name) in names.split(',').enumerate() {
        let root = Path::new(&dir).join(name);
        if !root.exists() {
            eprintln!("{name} not fetched; skipped");
            continue;
        }
        let l = load(&root, &mut ctx, usize::MAX);
        let files = l.files.len();
        let t = run(l, &mut ctx, 0x416_1000 + i as u64, steps, false);
        eprintln!("{name}: {files} source files, {t:?}");
    }
}
