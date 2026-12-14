//! Crate discovery (SDD 5.2): packages from `Cargo.toml` texts, the crate
//! roots of each package, and which workspace crates each crate can name.
//! Manifests are read as text with the `toml` crate; nothing is run, and
//! `Cargo.lock` is not read.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use atlas_core::{Lang, RepoPath};

use super::super::Manifests;
use crate::core::{FileIdx, FileMap, Repo};

/// What a crate root builds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CrateKind {
    Lib,
    Bin,
    Test,
    Example,
    Bench,
    Build,
}

/// One crate: a root file and the names it can use for other crates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crate {
    /// The crate name (hyphens as underscores).
    pub name: String,
    pub kind: CrateKind,
    pub root: FileIdx,
    pub package: usize,
}

/// What a name in a crate's extern prelude points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Extern {
    /// The library crate of a workspace package (index into the crates).
    Crate(usize),
    /// A crate outside the workspace (crates.io, git, the standard library).
    Outside,
}

/// One package (a `Cargo.toml` with `[package]`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Package {
    /// The folder holding the manifest, without a trailing `/`; empty at the
    /// repository root.
    pub dir: String,
    pub name: String,
    /// Whether the manifest was read. Without it, every workspace library
    /// is a dependency (conventions only).
    pub read: bool,
    /// Edition 2015 (the manifest gives none, or "2015"): paths may start
    /// at the crate root.
    pub edition_2015: bool,
    deps: Vec<Dep>,
    dev_deps: Vec<Dep>,
    build_deps: Vec<Dep>,
}

/// One dependency entry: the table key (underscored), the folder of a
/// path dependency, and whether `package =` renames it.
type Dep = (String, Option<String>, bool);

/// Every crate of the workspace and their extern preludes.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Crates {
    pub packages: Vec<Package>,
    pub crates: Vec<Crate>,
    /// Per crate: local name to target, sorted.
    pub externs: Vec<BTreeMap<String, Extern>>,
    /// Per file of the repository, the package holding it (innermost).
    pub file_pkg: Vec<Option<usize>>,
    /// Per package, its Rust files.
    pub files: Vec<Vec<FileIdx>>,
    /// Every path a target was looked for at (story #418): a file added or
    /// removed at one of them, or under a folder of automatic targets, may
    /// change the crates.
    pub target_paths: BTreeSet<String>,
}

/// `-` to `_`, as Cargo makes crate names.
fn crate_name(s: &str) -> String {
    s.replace('-', "_")
}

/// `dir` joined with the relative path `rel`, with `.` and `..` folded.
/// `None` when `..` leaves the repository or `rel` is absolute.
pub(crate) fn join(dir: &str, rel: &str) -> Option<String> {
    if rel.starts_with('/') || rel.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

fn under(dir: &str, path: &str) -> Option<String> {
    if dir.is_empty() {
        Some(path.to_owned())
    } else {
        path.strip_prefix(dir)?.strip_prefix('/').map(str::to_owned)
    }
}

/// A repository path as text; `None` for a path that is not UTF-8.
pub(crate) fn text(p: &RepoPath) -> Option<&str> {
    std::str::from_utf8(p.as_bytes()).ok()
}

/// One dependency table: (local name, folder of a workspace path
/// dependency). `ws` is the workspace root's folder and its
/// `[workspace.dependencies]`, for `workspace = true` entries.
fn read_deps(
    t: Option<&toml::Value>,
    dir: &str,
    ws: Option<&(String, toml::Table)>,
    out: &mut Vec<Dep>,
) {
    let Some(t) = t.and_then(toml::Value::as_table) else {
        return;
    };
    for (key, v) in t {
        let mut path = None;
        let mut renamed = false;
        if let Some(v) = v.as_table() {
            renamed = v.contains_key("package");
            if let Some(p) = v.get("path").and_then(toml::Value::as_str) {
                path = join(dir, p);
            } else if v.get("workspace").and_then(toml::Value::as_bool) == Some(true)
                && let Some((ws_dir, deps)) = ws
                && let Some(d) = deps.get(key).and_then(toml::Value::as_table)
            {
                renamed |= d.contains_key("package");
                path = d
                    .get("path")
                    .and_then(toml::Value::as_str)
                    .and_then(|p| join(ws_dir, p));
            }
        }
        out.push((crate_name(key), path, renamed));
    }
}

/// Every dependency table of a manifest, including `[target.*]` ones.
fn deps_of(m: &toml::Table, dir: &str, ws: Option<&(String, toml::Table)>, pkg: &mut Package) {
    let mut tables: Vec<&toml::Table> = vec![m];
    if let Some(targets) = m.get("target").and_then(toml::Value::as_table) {
        tables.extend(targets.values().filter_map(toml::Value::as_table));
    }
    for t in tables {
        read_deps(t.get("dependencies"), dir, ws, &mut pkg.deps);
        for k in ["dev-dependencies", "dev_dependencies"] {
            read_deps(t.get(k), dir, ws, &mut pkg.dev_deps);
        }
        for k in ["build-dependencies", "build_dependencies"] {
            read_deps(t.get(k), dir, ws, &mut pkg.build_deps);
        }
    }
}

/// The `path` of each `[[name]]` target entry, with its `name`.
fn targets<'t>(m: &'t toml::Table, key: &str) -> Vec<(Option<&'t str>, Option<&'t str>)> {
    m.get(key)
        .and_then(toml::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(toml::Value::as_table)
                .map(|t| {
                    (
                        t.get("name").and_then(toml::Value::as_str),
                        t.get("path").and_then(toml::Value::as_str),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Read the packages and crates of `repo`.
pub(crate) fn discover(repo: &Repo, manifests: &Manifests) -> Crates {
    // Parsed manifests by folder.
    let mut parsed: BTreeMap<String, toml::Table> = BTreeMap::new();
    for (p, t) in manifests {
        let Some(p) = text(p) else { continue };
        if (p == "Cargo.toml" || p.ends_with("/Cargo.toml"))
            && let Ok(t) = t.trim_start_matches('\u{feff}').parse::<toml::Table>()
        {
            parsed.insert(parent(p).to_owned(), t);
        }
    }
    // Workspace roots: folder and `[workspace.dependencies]`.
    let workspaces: BTreeMap<&str, (String, toml::Table)> = parsed
        .iter()
        .filter_map(|(d, t)| {
            let ws = t.get("workspace")?.as_table()?;
            let deps = ws
                .get("dependencies")
                .and_then(toml::Value::as_table)
                .cloned()
                .unwrap_or_default();
            Some((d.as_str(), (d.clone(), deps)))
        })
        .collect();
    let workspace_of = |dir: &str| {
        let mut d = dir;
        loop {
            if let Some(w) = workspaces.get(d) {
                return Some(w);
            }
            if d.is_empty() {
                return None;
            }
            d = parent(d);
        }
    };

    let mut c = Crates::default();
    let mut tables: Vec<Option<&toml::Table>> = Vec::new();
    for (dir, m) in &parsed {
        let Some(name) = m
            .get("package")
            .and_then(toml::Value::as_table)
            .and_then(|p| p.get("name"))
            .and_then(toml::Value::as_str)
        else {
            continue;
        };
        let mut pkg = Package {
            dir: dir.clone(),
            name: crate_name(name),
            read: true,
            // Cargo's default edition is 2015; an inherited one is newer.
            edition_2015: m
                .get("package")
                .and_then(|p| p.get("edition"))
                .is_none_or(|e| e.as_str() == Some("2015")),
            deps: Vec::new(),
            dev_deps: Vec::new(),
            build_deps: Vec::new(),
        };
        deps_of(m, dir, workspace_of(dir), &mut pkg);
        c.packages.push(pkg);
        tables.push(Some(m));
    }
    // Units whose manifest was not given: conventions only.
    for u in repo.units() {
        if u.manifest != "Cargo.toml" {
            continue;
        }
        let Some(dir) = text(u.root) else { continue };
        if parsed.contains_key(dir) {
            continue;
        }
        c.packages.push(Package {
            dir: dir.to_owned(),
            name: crate_name(u.name),
            read: false,
            edition_2015: false,
            deps: Vec::new(),
            dev_deps: Vec::new(),
            build_deps: Vec::new(),
        });
        tables.push(None);
    }
    // Sorted by folder so crate order does not depend on where a package
    // came from.
    let mut order: Vec<usize> = (0..c.packages.len()).collect();
    order.sort_by(|&a, &b| c.packages[a].dir.cmp(&c.packages[b].dir));
    c.packages = order.iter().map(|&i| c.packages[i].clone()).collect();
    let tables: Vec<Option<&toml::Table>> = order.iter().map(|&i| tables[i]).collect();
    let by_dir: HashMap<&str, usize> = c
        .packages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.dir.as_str(), i))
        .collect();

    // Rust files by package (innermost package folder holding them).
    let mut files_of: Vec<Vec<(FileIdx, String)>> = vec![Vec::new(); c.packages.len()];
    c.file_pkg = vec![None; repo.files().len()];
    for (i, f) in repo.files().iter().enumerate() {
        if f.lang != Lang::Rust {
            continue;
        }
        let Some(p) = text(f.path) else { continue };
        let mut d = parent(p);
        loop {
            if let Some(&k) = by_dir.get(d) {
                if let Some(rel) = under(d, p) {
                    files_of[k].push((i as FileIdx, rel));
                    c.file_pkg[i] = Some(k);
                }
                break;
            }
            if d.is_empty() {
                break;
            }
            d = parent(d);
        }
    }

    let asked: RefCell<BTreeSet<String>> = RefCell::new(BTreeSet::new());
    for (pi, pkg) in c.packages.iter().enumerate() {
        let m = tables[pi];
        let files = &files_of[pi];
        let find = |rel: &str| -> Option<FileIdx> {
            let full = join(&pkg.dir, rel)?;
            asked.borrow_mut().insert(full.clone());
            repo.file_index(&RepoPath::from_bytes(full).ok()?)
        };
        let mut roots: Vec<(CrateKind, String, FileIdx)> = Vec::new();
        let mut add = |kind, name: String, f: Option<FileIdx>| {
            if let Some(f) = f
                && !roots.iter().any(|r| r.2 == f)
            {
                roots.push((kind, crate_name(&name), f));
            }
        };
        let lib = m.and_then(|m| m.get("lib")).and_then(toml::Value::as_table);
        let lib_name = lib
            .and_then(|l| l.get("name"))
            .and_then(toml::Value::as_str)
            .map_or_else(|| pkg.name.clone(), crate_name);
        let lib_path = lib
            .and_then(|l| l.get("path"))
            .and_then(toml::Value::as_str)
            .unwrap_or("src/lib.rs");
        add(CrateKind::Lib, lib_name, find(lib_path));
        let explicit = |key: &str| m.map(|m| targets(m, key)).unwrap_or_default();
        for (name, path) in explicit("bin") {
            let name = name.unwrap_or(&pkg.name).to_owned();
            let f = match path {
                Some(p) => find(p),
                None => find(&format!("src/bin/{name}.rs"))
                    .or(find(&format!("src/bin/{name}/main.rs")))
                    .or(find("src/main.rs")),
            };
            add(CrateKind::Bin, name, f);
        }
        add(CrateKind::Bin, pkg.name.clone(), find("src/main.rs"));
        for (key, dir, kind) in [
            ("test", "tests", CrateKind::Test),
            ("example", "examples", CrateKind::Example),
            ("bench", "benches", CrateKind::Bench),
        ] {
            for (name, path) in explicit(key) {
                let f = match (path, name) {
                    (Some(p), _) => find(p),
                    (None, Some(n)) => {
                        find(&format!("{dir}/{n}.rs")).or(find(&format!("{dir}/{n}/main.rs")))
                    }
                    (None, None) => None,
                };
                add(kind, name.unwrap_or("target").to_owned(), f);
            }
        }
        // Automatic targets: `src/bin/*.rs`, `src/bin/*/main.rs`, and the
        // same shapes under `tests`, `examples` and `benches`.
        // `autobins = false` and the like turn them off.
        let auto_on = |key: &str| {
            m.and_then(|m| m.get("package"))
                .and_then(|p| p.get(key))
                .and_then(toml::Value::as_bool)
                != Some(false)
        };
        let auto: Vec<(&str, CrateKind)> = [
            ("src/bin/", CrateKind::Bin, "autobins"),
            ("tests/", CrateKind::Test, "autotests"),
            ("examples/", CrateKind::Example, "autoexamples"),
            ("benches/", CrateKind::Bench, "autobenches"),
        ]
        .into_iter()
        .filter(|(_, _, key)| auto_on(key))
        .map(|(p, k, _)| (p, k))
        .collect();
        for (f, rel) in files {
            for &(prefix, kind) in &auto {
                let Some(rest) = rel.strip_prefix(prefix) else {
                    continue;
                };
                let name = match rest.split('/').collect::<Vec<_>>().as_slice() {
                    [one] => one.strip_suffix(".rs"),
                    [d, "main.rs"] => Some(*d),
                    _ => None,
                };
                if let Some(n) = name {
                    add(kind, n.to_owned(), Some(*f));
                }
            }
        }
        let build = m
            .and_then(|m| m.get("package"))
            .and_then(|p| p.get("build"))
            .and_then(toml::Value::as_str)
            .unwrap_or("build.rs");
        add(
            CrateKind::Build,
            "build_script_build".to_owned(),
            find(build),
        );

        roots.sort_by_key(|r| (r.0, r.2));
        for (kind, name, root) in roots {
            c.crates.push(Crate {
                name,
                kind,
                root,
                package: pi,
            });
        }
    }

    // Extern preludes.
    let lib_of: Vec<Option<usize>> = (0..c.packages.len())
        .map(|p| {
            c.crates
                .iter()
                .position(|k| k.package == p && k.kind == CrateKind::Lib)
        })
        .collect();
    let target = |path: &Option<String>| -> Extern {
        match path.as_deref().and_then(|d| by_dir.get(d)) {
            Some(&p) => lib_of[p].map_or(Extern::Outside, Extern::Crate),
            None => Extern::Outside,
        }
    };
    for k in &c.crates {
        let pkg = &c.packages[k.package];
        let mut ex: BTreeMap<String, Extern> = BTreeMap::new();
        if !pkg.read {
            for (p, l) in lib_of.iter().enumerate() {
                if let Some(l) = *l
                    && p != k.package
                {
                    ex.entry(c.crates[l].name.clone())
                        .or_insert(Extern::Crate(l));
                }
            }
        }
        let mut lists: Vec<&Vec<Dep>> = Vec::new();
        // Every `cfg` branch is indexed (SDD 21), `cfg(test)` code of a
        // library included: development dependencies are visible to all
        // crates but the build script.
        match k.kind {
            CrateKind::Build => lists.push(&pkg.build_deps),
            _ => {
                lists.push(&pkg.deps);
                lists.push(&pkg.dev_deps);
            }
        }
        for list in lists {
            for (key, path, renamed) in list {
                let t = target(path);
                // Without `package =`, the crate is named by its library
                // (`[lib] name`), not the table key.
                let name = match t {
                    Extern::Crate(l) if !renamed => c.crates[l].name.clone(),
                    _ => key.clone(),
                };
                ex.insert(name, t);
            }
        }
        if k.kind != CrateKind::Lib
            && k.kind != CrateKind::Build
            && let Some(l) = lib_of[k.package]
        {
            ex.insert(c.crates[l].name.clone(), Extern::Crate(l));
        }
        c.externs.push(ex);
    }
    c.files = files_of
        .into_iter()
        .map(|v| v.into_iter().map(|(f, _)| f).collect())
        .collect();
    c.target_paths = asked.into_inner();
    c
}

impl Crates {
    /// The package holding a Rust file at `path` (innermost package
    /// folder), as [`discover`] finds it.
    pub(crate) fn package_of_path(&self, path: &str) -> Option<usize> {
        let mut d = parent(path);
        loop {
            // The last package of a folder, as the map in `discover`.
            if let Some(k) = self.packages.iter().rposition(|p| p.dir == d) {
                return under(d, path).map(|_| k);
            }
            if d.is_empty() {
                return None;
            }
            d = parent(d);
        }
    }

    /// Whether a Rust file added or removed at `path` may change the
    /// crates: a target was looked for there, or it has the shape of an
    /// automatic target of its package (`src/bin/x.rs`, `tests/x/main.rs`
    /// and the like, whether or not they are turned off).
    pub(crate) fn may_root(&self, path: &str) -> bool {
        if self.target_paths.contains(path) {
            return true;
        }
        let Some(k) = self.package_of_path(path) else {
            return false;
        };
        let rel = under(&self.packages[k].dir, path).unwrap_or_default();
        ["src/bin/", "tests/", "examples/", "benches/"]
            .iter()
            .any(|p| {
                // The shapes `discover` takes as automatic targets.
                rel.strip_prefix(p).is_some_and(|rest| {
                    matches!(
                        rest.split('/').collect::<Vec<_>>().as_slice(),
                        [one] if one.ends_with(".rs")
                    ) || matches!(
                        rest.split('/').collect::<Vec<_>>().as_slice(),
                        [_, "main.rs"]
                    )
                })
            })
    }

    /// Move every file index by `map` (story #418), with the Rust files
    /// `added` (new indexes) put in their packages. The roots must all be
    /// kept ([`Crates::may_root`]).
    /// False, with nothing moved, when a crate root is gone.
    pub(crate) fn moved(&mut self, new: &Repo, map: &FileMap) -> bool {
        if self.crates.iter().any(|k| map.new_of(k.root).is_none()) {
            return false;
        }
        for k in &mut self.crates {
            k.root = map.new_of(k.root).expect("checked above");
        }
        let file_pkg = std::mem::take(&mut self.file_pkg);
        self.file_pkg = map.remap_vec(file_pkg, || None);
        for v in &mut self.files {
            v.retain_mut(|f| match map.new_of(*f) {
                Some(n) => {
                    *f = n;
                    true
                }
                None => false,
            });
        }
        for a in map.added() {
            let f = new.file(a);
            if f.lang != Lang::Rust {
                continue;
            }
            let Some(p) = text(f.path) else { continue };
            if let Some(k) = self.package_of_path(p) {
                self.file_pkg[a as usize] = Some(k);
                let v = &mut self.files[k];
                let at = v.partition_point(|&x| x < a);
                v.insert(at, a);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_folds_dots() {
        assert_eq!(join("a/b", "../c").as_deref(), Some("a/c"));
        assert_eq!(join("", "./x/y.rs").as_deref(), Some("x/y.rs"));
        assert_eq!(join("a", "../../x"), None);
        assert_eq!(join("a", "/abs"), None);
        assert_eq!(join("a", "b/"), Some("a/b".to_owned()));
    }

    #[test]
    fn dependency_tables() {
        let m: toml::Table = r#"
            [dependencies]
            local-a = { path = "../a" }
            renamed = { path = "../b", package = "b-pkg" }
            inherited = { workspace = true }
            serde = "1"
            [target.'cfg(unix)'.dev-dependencies]
            unix-only = { path = "../u" }
        "#
        .parse()
        .unwrap();
        let ws: toml::Table = r#"inherited = { path = "crates/inh" }"#.parse().unwrap();
        let ws = ("".to_owned(), ws);
        let mut pkg = Package {
            dir: "crates/app".into(),
            name: "app".into(),
            read: true,
            edition_2015: false,
            deps: Vec::new(),
            dev_deps: Vec::new(),
            build_deps: Vec::new(),
        };
        deps_of(&m, "crates/app", Some(&ws), &mut pkg);
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(
            pkg.deps,
            [
                ("inherited".to_owned(), some("crates/inh"), false),
                ("local_a".to_owned(), some("crates/a"), false),
                ("renamed".to_owned(), some("crates/b"), true),
                ("serde".to_owned(), None, false),
            ]
        );
        assert_eq!(
            pkg.dev_deps,
            [("unix_only".to_owned(), some("crates/u"), false)]
        );
    }

    #[test]
    fn relative_paths() {
        assert_eq!(under("a", "a/b.rs").as_deref(), Some("b.rs"));
        assert_eq!(under("", "b.rs").as_deref(), Some("b.rs"));
        assert_eq!(under("a", "ab/c.rs"), None);
        assert_eq!(parent("a/b/c.rs"), "a/b");
        assert_eq!(parent("c.rs"), "");
    }
}
