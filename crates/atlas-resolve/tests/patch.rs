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
//!
//! Story #418 adds batches that also add, delete and rename files, with or
//! without the `mod` lines that name them, through
//! [`SymbolTable::patch_files`] and [`StateSet::update_files`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_core::{FileRefs, Lang, NodeId, NodeKind, RepoPath};
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileIdx, FileInput, FileMap, Registry, Repo, StateUpdate, SymbolIn, SymbolTable, UnitIn,
    resolve_file,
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

/// The folder a Rust file's `mod x;` lines look in.
fn mod_dir(path: &str) -> String {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    match file {
        "mod.rs" | "lib.rs" | "main.rs" => dir.to_owned(),
        _ => path.strip_suffix(".rs").unwrap_or(path).to_owned(),
    }
}

fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

fn ext(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, e)| e)
}

/// What one batch of [`run_files`] did to the file list.
#[derive(Default, Debug)]
struct SetTally {
    steps: usize,
    states: StateUpdate,
    /// Batches whose states were all updated in place.
    in_place: usize,
    /// Batches that added, removed or renamed a Rust file, and of those,
    /// the ones updated in place.
    rust_batches: usize,
    rust_in_place: usize,
}

fn text_of(p: &RepoPath) -> String {
    String::from_utf8_lossy(p.as_bytes()).into_owned()
}

/// `steps` seeded batches that add, delete and rename files (Rust ones
/// with their `mod` lines half of the time) and edit others; the table and
/// states patched across the file list change must equal fresh ones, and
/// every file resolve the same on both.
fn run_files(mut l: Loaded, ctx: &mut ThreadCtx, seed: u64, steps: usize) -> SetTally {
    let mut registry = Registry::baseline();
    for r in lang::all(Arc::clone(&l.manifests)) {
        registry.register(r);
    }
    let mut rng = Lcg(seed);
    let mut tally = SetTally::default();
    l.files.sort_by(|a, b| a.path.cmp(&b.path));
    let (mut table, mut states) = {
        let r = repo(&l.files, &l.units);
        (SymbolTable::build(&r), registry.states(&r))
    };
    for step in 0..steps {
        let n = l.files.len();
        // The new texts by path (`None`: removed), and files added.
        let mut texts: Vec<Option<String>> = l.files.iter().map(|f| Some(f.text.clone())).collect();
        let mut added: Vec<(RepoPath, Lang, Option<NodeId>, String)> = Vec::new();
        let mut edited: Vec<usize> = Vec::new();
        let mut rust_set = false;
        // Replace `mod from;` by `to` in every Rust file still there.
        let remod = |texts: &mut Vec<Option<String>>, from: &str, to: &str| -> Vec<usize> {
            let mut hit = Vec::new();
            for (i, f) in l.files.iter().enumerate() {
                if f.lang != Lang::Rust {
                    continue;
                }
                if let Some(t) = &mut texts[i]
                    && t.contains(&format!("mod {from};"))
                {
                    *t = t.replace(&format!("mod {from};"), to);
                    hit.push(i);
                }
            }
            hit
        };
        for _ in 0..1 + rng.below(3) {
            let i = rng.below(n);
            let f = &l.files[i];
            if texts[i].is_none() {
                continue;
            }
            let path = text_of(&f.path);
            let with_mod = f.lang == Lang::Rust && rng.below(2) == 0;
            match rng.below(4) {
                0 => {
                    // Add a file beside or under `f`, a copy of another.
                    let donor = &l.files[rng.below(n)];
                    if family(donor.lang) != family(f.lang) {
                        continue;
                    }
                    let name = format!("zadd{step}x{}", added.len());
                    let dir = if f.lang == Lang::Rust {
                        mod_dir(&path)
                    } else {
                        path.rsplit_once('/')
                            .map_or(String::new(), |(d, _)| d.to_owned())
                    };
                    let to = if dir.is_empty() {
                        format!("{name}.{}", ext(&path))
                    } else {
                        format!("{dir}/{name}.{}", ext(&path))
                    };
                    if with_mod && let Some(t) = &mut texts[i] {
                        t.push_str(&format!("\npub mod {name};\n"));
                        edited.push(i);
                    }
                    rust_set |= f.lang == Lang::Rust;
                    added.push((
                        RepoPath::from_bytes(to).unwrap(),
                        f.lang,
                        f.unit,
                        donor.text.clone(),
                    ));
                }
                1 => {
                    // Delete `f`, and its `mod` lines.
                    texts[i] = None;
                    rust_set |= f.lang == Lang::Rust;
                    if with_mod {
                        edited.extend(remod(&mut texts, stem(&path), ""));
                    }
                }
                2 => {
                    // Rename `f` in its folder, and its `mod` lines.
                    let name = format!("zren{step}x{}", added.len());
                    let to = match path.rsplit_once('/') {
                        Some((d, _)) => format!("{d}/{name}.{}", ext(&path)),
                        None => format!("{name}.{}", ext(&path)),
                    };
                    let text = texts[i].take().unwrap();
                    rust_set |= f.lang == Lang::Rust;
                    if with_mod {
                        edited.extend(remod(&mut texts, stem(&path), &format!("mod {name};")));
                    }
                    added.push((RepoPath::from_bytes(to).unwrap(), f.lang, f.unit, text));
                }
                _ => {
                    texts[i] = Some(edit(&mut rng, &l.files, i, step));
                    edited.push(i);
                }
            }
        }
        added.retain(|a| !l.files.iter().any(|f| f.path == a.0));
        added.sort_by(|a, b| a.0.cmp(&b.0));
        added.dedup_by(|a, b| a.0 == b.0);
        edited.sort_unstable();
        edited.dedup();
        // The new list, sorted by path.
        let mut new_files: Vec<Src> = Vec::new();
        let mut removed: Vec<FileIdx> = Vec::new();
        for (i, f) in l.files.iter().enumerate() {
            match &texts[i] {
                None => removed.push(i as FileIdx),
                Some(t) if edited.binary_search(&i).is_ok() => {
                    let (s, r) = extract(ctx, f.lang, &f.path, t);
                    new_files.push(Src {
                        path: f.path.clone(),
                        lang: f.lang,
                        unit: f.unit,
                        text: t.clone(),
                        symbols: s,
                        refs: r,
                    });
                }
                Some(_) => new_files.push(Src {
                    path: f.path.clone(),
                    lang: f.lang,
                    unit: f.unit,
                    text: f.text.clone(),
                    symbols: f.symbols.clone(),
                    refs: f.refs.clone(),
                }),
            }
        }
        for (path, lang, unit, text) in added {
            let (s, r) = extract(ctx, lang, &path, &text);
            new_files.push(Src {
                path,
                lang,
                unit,
                text,
                symbols: s,
                refs: r,
            });
        }
        new_files.sort_by(|a, b| a.path.cmp(&b.path));
        {
            let old = repo(&l.files, &l.units);
            let new = repo(&new_files, &l.units);
            let map = FileMap::by_path(&old, &new, &removed).expect("map");
            let changed: Vec<FileIdx> = edited
                .iter()
                .filter(|&&i| texts[i].is_some())
                .filter_map(|&i| map.new_of(i as FileIdx))
                .collect();
            table.patch_files(&old, &new, &map, &changed);
            let up = states.update_files(&registry, &old, &new, &map, &changed);
            tally.states.updated += up.updated;
            tally.states.rebuilt += up.rebuilt;
            tally.states.kept += up.kept;
            tally.in_place += usize::from(up.rebuilt == 0);
            if rust_set && !map.is_identity() {
                tally.rust_batches += 1;
                tally.rust_in_place += usize::from(up.rebuilt == 0);
            }
            let fresh_table = SymbolTable::build(&new);
            let fresh = registry.states(&new);
            let what = || {
                let gone: Vec<String> = map.removed().map(|o| text_of(old.file(o).path)).collect();
                let came: Vec<String> = map.added().map(|a| text_of(new.file(a).path)).collect();
                let ch: Vec<String> = changed.iter().map(|&c| text_of(new.file(c).path)).collect();
                format!("step {step}, removed {gone:?}, added {came:?}, changed {ch:?}, {up:?}")
            };
            assert!(table.same(&fresh_table), "table: {}", what());
            assert!(fresh_table.same(&table), "table: {}", what());
            assert!(states.same(&fresh), "states: {}", what());
            let a = states.view(&registry, &new);
            let b = fresh.view(&registry, &new);
            for fi in 0..new.files().len() as FileIdx {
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

#[test]
fn added_deleted_and_renamed_files_patch_like_a_fresh_build_on_the_fixtures() {
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    for (name, seed) in [
        ("rust_ws", 0x418_0001),
        ("py_pkg", 0x418_0002),
        ("ts_mono", 0x418_0003),
    ] {
        let l = load(&fixture(name), &mut ctx, usize::MAX);
        let t = run_files(l, &mut ctx, seed, 150);
        eprintln!("{name}: {t:?}");
        assert_eq!(t.steps, 150);
        if name == "rust_ws" {
            assert!(t.rust_in_place >= 10, "{name}: {t:?}");
        } else {
            assert_eq!(t.in_place, 150, "{name}: {t:?}");
        }
    }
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

/// [`run_files`] on the test repositories (`ATLAS_TEST_REPOS`;
/// `ATLAS_PATCH_REPOS`, default `ripgrep,tokio,django,excalidraw`;
/// `ATLAS_PATCH_STEPS`, default 100). Every file is resolved on both.
#[test]
#[ignore]
fn added_deleted_and_renamed_files_patch_like_a_fresh_build_on_test_repositories() {
    let Ok(dir) = std::env::var("ATLAS_TEST_REPOS") else {
        eprintln!("ATLAS_TEST_REPOS not set; skipped");
        return;
    };
    let names = std::env::var("ATLAS_PATCH_REPOS")
        .unwrap_or_else(|_| "ripgrep,tokio,django,excalidraw".into());
    let steps: usize = std::env::var("ATLAS_PATCH_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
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
        let t = run_files(l, &mut ctx, 0x418_1000 + i as u64, steps);
        eprintln!("{name}: {files} source files, {t:?}");
    }
}

/// Write `files` under a fresh folder `name` in the test temp folder.
fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("patch418")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    for (p, text) in files {
        let at = root.join(p);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    root
}

/// One change of a small workspace from `before` to `after` (paths and
/// texts; a path in both with another text changed, one in `before` only
/// removed, one in `after` only added), patched with
/// [`StateSet::update_files`]: the states must equal fresh ones and every
/// file resolve the same. Returns whether they were updated in place.
fn scenario(name: &str, before: &[(&str, &str)], after: &[(&str, &str)]) -> bool {
    sequence(name, &[before, after])[0]
}

/// [`scenario`] through several stages on one kept state: each step
/// patched from the one before, compared with a fresh build. Whether each
/// step was in place.
fn sequence(name: &str, stages: &[&[(&str, &str)]]) -> Vec<bool> {
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let loaded: Vec<Loaded> = stages
        .iter()
        .enumerate()
        .map(|(i, s)| load(&tree(&format!("{name}-{i}"), s), &mut ctx, usize::MAX))
        .collect();
    let mut registry = Registry::baseline();
    for r in lang::all(Arc::clone(&loaded[0].manifests)) {
        registry.register(r);
    }
    let first = repo(&loaded[0].files, &loaded[0].units);
    let mut table = SymbolTable::build(&first);
    let mut states = registry.states(&first);
    let text = |l: &Loaded, p: &RepoPath| {
        l.files
            .iter()
            .find(|f| &f.path == p)
            .map(|f| f.text.clone())
    };
    let mut out = Vec::new();
    for (step, w) in loaded.windows(2).enumerate() {
        let (a, b) = (&w[0], &w[1]);
        let old = repo(&a.files, &a.units);
        let new = repo(&b.files, &b.units);
        let removed: Vec<FileIdx> = (0..old.files().len() as FileIdx)
            .filter(|&o| text(b, old.file(o).path).is_none())
            .collect();
        let map = FileMap::by_path(&old, &new, &removed).expect("map");
        let changed: Vec<FileIdx> = (0..new.files().len() as FileIdx)
            .filter(|&n| {
                map.old_of(n)
                    .is_some_and(|o| text(a, old.file(o).path) != text(b, new.file(n).path))
            })
            .collect();
        table.patch_files(&old, &new, &map, &changed);
        let up = states.update_files(&registry, &old, &new, &map, &changed);
        let fresh_table = SymbolTable::build(&new);
        let fresh = registry.states(&new);
        assert!(table.same(&fresh_table), "{name} step {step}: table");
        assert!(states.same(&fresh), "{name} step {step}: states, {up:?}");
        let (x, y) = (states.view(&registry, &new), fresh.view(&registry, &new));
        for fi in 0..new.files().len() as FileIdx {
            let p = resolve_file(&new, &table, &x, fi);
            let q = resolve_file(&new, &fresh_table, &y, fi);
            assert_eq!(p.edges, q.edges, "{name} step {step}: edges of file {fi}");
        }
        out.push(up.rebuilt == 0);
    }
    out
}

const CARGO: &str = "[package]\nname = \"w\"\nedition = \"2021\"\n";

/// Each case of the Rust tree patch across a file-list change (story
/// #418), in place or built again, against a fresh build.
#[test]
fn rust_file_list_changes_patch_or_rebuild_like_a_fresh_build() {
    let lib = "pub mod a;\npub fn top() -> u32 { a::f() }\n";
    let a = "pub fn f() -> u32 { 1 }\n";
    let base = [("Cargo.toml", CARGO), ("src/lib.rs", lib), ("src/a.rs", a)];
    // A file added with its `mod` line, used from the root: in place.
    let lib2 = "pub mod a;\npub mod b;\npub fn top() -> u32 { a::f() + b::g() }\n";
    let b = "pub fn g() -> u32 { crate::a::f() }\nmod inner { pub fn h() {} }\n";
    let added = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib2),
        ("src/a.rs", a),
        ("src/b.rs", b),
    ];
    assert!(scenario("declared-add", &base, &added));
    // The same taken away again, and renamed: in place.
    // The file deleted and its `mod` line kept: the line finds nothing.
    let dangling = [("Cargo.toml", CARGO), ("src/lib.rs", lib2), ("src/a.rs", a)];
    assert!(scenario("declared-remove-line-kept", &added, &dangling));
    assert!(scenario("declared-remove", &added, &base));
    let lib3 = lib2.replace("b::", "c::").replace("mod b;", "mod c;");
    let renamed = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib3.as_str()),
        ("src/a.rs", a),
        ("src/c.rs", b),
    ];
    assert!(scenario("declared-rename", &added, &renamed));
    // A file outside any package, and one in a package no rule infers
    // (under `src/bin/x/`, not a target): in place.
    let mut loose = base.to_vec();
    loose.push(("scripts/tool.rs", "pub fn t() {}\n"));
    assert!(scenario("unpackaged-add", &base, &loose));
    let mut detached = base.to_vec();
    detached.push(("other/x.rs", "pub fn x() -> u32 { crate::a::f() }\n"));
    assert!(scenario("detached-add", &base, &detached));
    assert!(scenario("detached-remove", &detached, &base));
    // Built again: a file a rule infers (a lib's file no `mod` names).
    let mut inferred = base.to_vec();
    inferred.push(("src/z.rs", "pub fn z() {}\n"));
    assert!(!scenario("inferred-add", &base, &inferred));
    // `a.rs` removed while `a/mod.rs` is there: the `mod a;` now finds it.
    let mut both = base.to_vec();
    both.push(("src/a/mod.rs", "pub fn f() -> u32 { 2 }\n"));
    let only_dir = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib),
        ("src/a/mod.rs", "pub fn f() -> u32 { 2 }\n"),
    ];
    assert!(!scenario("mod-rs-takes-over", &both, &only_dir));
    // A file two modules declare (one file in a library and a binary).
    let shared = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", "pub mod util;\n"),
        ("src/main.rs", "mod util;\nfn main() { util::u(); }\n"),
        ("src/util.rs", "pub mod deep;\npub fn u() {}\n"),
    ];
    let mut shared2 = shared.to_vec();
    shared2.push(("src/util/deep.rs", "pub fn d() {}\n"));
    assert!(!scenario("two-owners", &shared, &shared2));
    // A `mod` line taken away while its file stays (and a file added, so
    // the list changes): the file is no longer declared.
    let dropped = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", "pub fn top() -> u32 { 1 }\n"),
        ("src/a.rs", a),
        ("other/x.rs", "pub fn x() {}\n"),
        ("scripts/t.rs", "pub fn t() {}\n"),
    ];
    assert!(!scenario("mod-line-dropped", &detached, &dropped));
    // An added file whose own `mod` finds a file that had a module of its
    // own (detached): the new module claims it.
    let claimed_before = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib),
        ("src/a.rs", a),
        ("src/q/r.rs", "pub fn r() {}\n"),
        ("src/q/r/s.rs", "pub fn s() {}\n"),
    ];
    let claimed_after = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", "pub mod a;\npub mod q;\n"),
        ("src/a.rs", a),
        ("src/q.rs", "pub mod r;\n"),
        ("src/q/r.rs", "pub fn r() {}\n"),
        ("src/q/r/s.rs", "pub fn s() {}\n"),
    ];
    assert!(!scenario(
        "claims-existing",
        &claimed_before,
        &claimed_after
    ));
    // The same where the claimed file was detached (outside `src`).
    let detached_claim_before = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib),
        ("src/a.rs", a),
        ("other/x.rs", "pub fn x() {}\n"),
        ("other/x/y/z.rs", "pub fn z() {}\n"),
    ];
    let detached_claim_after = [
        ("Cargo.toml", CARGO),
        ("src/lib.rs", lib),
        ("src/a.rs", a),
        ("other/x.rs", "pub mod y;\npub fn x() {}\n"),
        ("other/x/y.rs", "pub mod z;\n"),
        ("other/x/y/z.rs", "pub fn z() {}\n"),
    ];
    assert!(!scenario(
        "claims-detached",
        &detached_claim_before,
        &detached_claim_after
    ));
    // Added, then deleted, then added again on one kept state: the dead
    // modules the delete leaves stay out of every lookup.
    assert_eq!(
        sequence(
            "add-delete-add",
            &[&base, &added, &base, &added, &renamed, &base]
        ),
        [true, true, true, true, true]
    );
    // A target path naming a file of another language (review of #421):
    // deleting it changes the crates, so the Rust state is built again
    // (it panicked before).
    let odd = "[package]\nname = \"w\"\nedition = \"2021\"\nbuild = \"gen.py\"\n";
    let with_gen = [
        ("Cargo.toml", odd),
        ("src/lib.rs", lib),
        ("src/a.rs", a),
        ("gen.py", "x = 1\n"),
    ];
    let without = [("Cargo.toml", odd), ("src/lib.rs", lib), ("src/a.rs", a)];
    assert!(!scenario("odd-target-removed", &with_gen, &without));
}

/// Issue #461: the Python state's rule that a nested function is no
/// unique-name target ([`atlas_resolve::core::Prepared::fallback_target`])
/// holds on a kept state: a function moved into a method and out again,
/// and a file holding one added and removed, resolve as a fresh build.
#[test]
fn python_nested_function_rule_holds_on_a_kept_state() {
    let use_ = "import forms\n\n\ndef save_related(form):\n    form.save_m2m()\n";
    let top = "def save_m2m():\n    pass\n\n\nclass FormSet:\n    def save(self):\n        pass\n";
    let nested = "class FormSet:\n    def save(self):\n        def save_m2m():\n            pass\n\n        self.save_m2m = save_m2m\n";
    let extra = "def make():\n    def save_m2m():\n        pass\n\n    return save_m2m\n";
    let a = [("forms.py", top), ("use.py", use_)];
    let b = [("forms.py", nested), ("use.py", use_)];
    let c = [("forms.py", top), ("use.py", use_), ("extra.py", extra)];
    let steps = sequence("py-nested", &[&a, &b, &a, &c, &a]);
    assert!(steps.iter().all(|&in_place| in_place), "{steps:?}");
}

/// Issue #461: a Python function or class local to a function is no
/// unique-name target, also for a reference from a file of another
/// language in the same unit (the target's language decides). A method
/// of a local class still is.
#[test]
fn python_locals_are_no_fallback_target_from_any_language() {
    let queries = Queries::new().expect("queries compile");
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let root = tree(
        "py-locals-mixed",
        &[
            ("pyproject.toml", "[project]\nname = \"w\"\n"),
            (
                "w/forms.py",
                "def make():\n    class Handler:\n        def run_local(self):\n            pass\n\n    def save_m2m():\n        pass\n\n    return Handler, save_m2m\n",
            ),
            (
                "w/use.py",
                "from w import forms\n\n\ndef h(form, x):\n    form.save_m2m()\n    Handler()\n    x.run_local()\n",
            ),
            (
                "w/admin.js",
                "export function go(form) {\n  form.save_m2m();\n}\n",
            ),
        ],
    );
    let l = load(&root, &mut ctx, usize::MAX);
    let r = repo(&l.files, &l.units);
    let mut registry = Registry::baseline();
    for x in lang::all(Arc::clone(&l.manifests)) {
        registry.register(x);
    }
    let units: Vec<_> = r.files().iter().map(|f| f.unit).collect();
    assert!(
        units.iter().all(|u| u.is_some() && *u == units[0]),
        "{units:?}"
    );
    let id = |q: &str| {
        r.files()
            .iter()
            .flat_map(|f| f.symbols)
            .find(|s| s.qualified == q)
            .map(|s| s.id)
            .unwrap_or_else(|| panic!("no symbol {q}"))
    };
    let (save, handler, run) = (
        id("make.save_m2m"),
        id("make.Handler"),
        id("make.Handler.run_local"),
    );
    let table = SymbolTable::build(&r);
    let states = registry.states(&r);
    let view = states.view(&registry, &r);
    let dsts: Vec<NodeId> = (0..r.files().len() as FileIdx)
        .flat_map(|fi| resolve_file(&r, &table, &view, fi).edges)
        .map(|e| e.dst)
        .collect();
    assert!(!dsts.contains(&save), "nested function reached");
    assert!(!dsts.contains(&handler), "local class reached");
    assert!(dsts.contains(&run), "a local class's method stays a target");
}

/// Issue #502: fields typed in `setUp` and other methods patch on a kept
/// state like a fresh build: the field's class changes, a second method
/// makes it unknown, and the base class holding it moves to another file.
#[test]
fn python_fields_from_set_up_hold_on_a_kept_state() {
    let m = "class A:\n    def get(self):\n        pass\n\n\nclass B:\n    def get(self):\n        pass\n";
    let base_a =
        "from m import A, B\n\n\nclass Base:\n    def setUp(self):\n        self.c = A()\n";
    let base_b =
        "from m import A, B\n\n\nclass Base:\n    def setUp(self):\n        self.c = B()\n";
    let base_both = "from m import A, B\n\n\nclass Base:\n    def setUp(self):\n        self.c = A()\n\n    def other(self):\n        self.c = B()\n";
    let t =
        "from base import Base\n\n\nclass T(Base):\n    def test(self):\n        self.c.get()\n";
    let t_own = "from m import A\n\n\nclass T:\n    @classmethod\n    def setUpClass(cls):\n        cls.c = A()\n\n    def test(self):\n        self.c.get()\n";
    let a = [("m.py", m), ("base.py", base_a), ("t.py", t)];
    let b = [("m.py", m), ("base.py", base_b), ("t.py", t)];
    let c = [("m.py", m), ("base.py", base_both), ("t.py", t)];
    let d = [("m.py", m), ("t.py", t_own)];
    let steps = sequence("py-setup-fields", &[&a, &b, &c, &a, &d, &a]);
    assert!(steps.iter().all(|&in_place| in_place), "{steps:?}");
}
