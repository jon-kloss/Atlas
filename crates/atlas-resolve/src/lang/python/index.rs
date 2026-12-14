//! Where Python modules are: path maps, source roots and the walk from a
//! dotted name to a module file or a namespace folder.

use std::collections::{BTreeSet, HashMap, HashSet};

use atlas_core::{Lang, RepoPath};

use super::Manifests;
use crate::core::{FileIdx, FileMap, Repo};

/// What a module name leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum M {
    /// A module file, or a package's `__init__` file.
    File(FileIdx),
    /// A folder with Python files and no `__init__.py` (a namespace
    /// package), by its repository path.
    Ns(String),
}

/// The result of resolving one module name.
#[derive(Debug)]
pub(super) struct ModRes {
    pub target: Option<M>,
    /// More than one file matched under different roots; `target` is the
    /// pick by the root rules.
    pub likely: bool,
    /// Nothing in the repository starts with the first segment: the name
    /// leaves the repository (standard library, installed package).
    pub outside: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct Index {
    /// Module files by path without extension (`a/b/c`).
    mods: HashMap<String, FileIdx>,
    /// Package `__init__` files by folder.
    pkgs: HashMap<String, FileIdx>,
    /// Folders with Python files at or below them.
    dirs: HashSet<String>,
    /// Source roots, shortest path first.
    pub roots: Vec<String>,
    /// The folder of each file, by file index (empty for other languages).
    dir_of: Vec<String>,
    is_pkg: Vec<bool>,
    pub python_files: usize,
    /// Each `pyproject.toml`'s folder and the source folders it names, read
    /// once from the manifests, so the index can be built again from paths
    /// alone (story #418).
    pyprojects: Vec<(String, Vec<String>)>,
}

pub(super) fn path_str(p: &RepoPath) -> String {
    String::from_utf8_lossy(p.as_bytes()).into_owned()
}

pub(super) fn join(base: &str, seg: &str) -> String {
    if base.is_empty() {
        seg.to_owned()
    } else {
        format!("{base}/{seg}")
    }
}

fn parent(dir: &str) -> Option<&str> {
    if dir.is_empty() {
        None
    } else {
        Some(dir.rsplit_once('/').map_or("", |(p, _)| p))
    }
}

impl Index {
    pub fn build(repo: &Repo, manifests: &Manifests) -> Index {
        let pyprojects = manifests
            .iter()
            .filter(|(p, _)| p.file_name() == Some(b"pyproject.toml"))
            .map(|(p, text)| {
                let root = p.parent().map(|p| path_str(&p)).unwrap_or_default();
                (root, pyproject_dirs(text))
            })
            .collect();
        Index::from_paths(repo, pyprojects)
    }

    /// An index of nothing, to swap in while one is moved.
    pub fn empty() -> Index {
        Index {
            mods: HashMap::new(),
            pkgs: HashMap::new(),
            dirs: HashSet::new(),
            roots: Vec::new(),
            dir_of: Vec::new(),
            is_pkg: Vec::new(),
            python_files: 0,
            pyprojects: Vec::new(),
        }
    }

    /// [`Index::build`] with the manifests already read.
    fn from_paths(repo: &Repo, pyprojects: Vec<(String, Vec<String>)>) -> Index {
        let n = repo.files().len();
        let mut ix = Index {
            mods: HashMap::new(),
            pkgs: HashMap::new(),
            dirs: HashSet::new(),
            roots: Vec::new(),
            dir_of: vec![String::new(); n],
            is_pkg: vec![false; n],
            python_files: 0,
            pyprojects,
        };
        // Files are sorted by path, so `a.py` comes before `a.pyi`: the
        // first one in stays.
        for (i, f) in repo.files().iter().enumerate() {
            if f.lang != Lang::Python {
                continue;
            }
            ix.python_files += 1;
            let p = path_str(f.path);
            let (dir, file) = p.rsplit_once('/').unwrap_or(("", p.as_str()));
            let stem = file
                .strip_suffix(".pyi")
                .or_else(|| file.strip_suffix(".py"))
                .unwrap_or(file);
            ix.dir_of[i] = dir.to_owned();
            let mut d = dir;
            loop {
                if !ix.dirs.insert(d.to_owned()) {
                    break;
                }
                match parent(d) {
                    Some(up) => d = up,
                    None => break,
                }
            }
            if stem == "__init__" {
                ix.is_pkg[i] = true;
                ix.pkgs.entry(dir.to_owned()).or_insert(i as FileIdx);
            } else {
                ix.mods.entry(join(dir, stem)).or_insert(i as FileIdx);
            }
        }
        ix.roots = ix.find_roots(repo);
        ix
    }

    /// The index for `new` after the file list changed from `old` by `map`
    /// (story #418). Built again from the paths when a Python file came or
    /// went (the module maps, folders and source roots depend on them);
    /// otherwise every file index moves and nothing else changes.
    pub fn moved(self, old: &Repo, new: &Repo, map: &FileMap) -> Index {
        let python = |r: &Repo, f: FileIdx| r.file(f).lang == Lang::Python;
        if map.removed().any(|f| python(old, f)) || map.added().any(|f| python(new, f)) {
            return Index::from_paths(new, self.pyprojects);
        }
        let mv = |f: &mut FileIdx| *f = map.new_of(*f).expect("Python files are kept");
        let mut ix = self;
        ix.mods.values_mut().for_each(mv);
        ix.pkgs.values_mut().for_each(mv);
        ix.dir_of = map.remap_vec(ix.dir_of, String::new);
        ix.is_pkg = map.remap_vec(ix.is_pkg, || false);
        ix
    }

    /// Source roots, in the order of the story's rule: units' own folders,
    /// `src` under them, folders a `pyproject.toml` names, the repository
    /// root, and the parent of every top-level package.
    fn find_roots(&self, repo: &Repo) -> Vec<String> {
        let mut roots: BTreeSet<String> = BTreeSet::new();
        roots.insert(String::new());
        let mut unit_roots: BTreeSet<String> = BTreeSet::new();
        for u in repo.units() {
            if matches!(u.manifest, "pyproject.toml" | "setup.py" | "setup.cfg") {
                unit_roots.insert(path_str(u.root));
            }
        }
        for (root, dirs) in &self.pyprojects {
            for d in dirs {
                let r = join(root, d);
                if self.dirs.contains(&r) {
                    roots.insert(r);
                }
            }
            unit_roots.insert(root.clone());
        }
        for u in &unit_roots {
            if self.dirs.contains(u) {
                roots.insert(u.clone());
            }
            let src = join(u, "src");
            if self.dirs.contains(&src) {
                roots.insert(src);
            }
        }
        for d in self.pkgs.keys() {
            if let Some(up) = parent(d)
                && !self.pkgs.contains_key(up)
            {
                roots.insert(up.to_owned());
            }
        }
        let mut v: Vec<String> = roots.into_iter().collect();
        v.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
        v
    }

    pub fn dir_of(&self, f: FileIdx) -> &str {
        &self.dir_of[f as usize]
    }

    pub fn is_pkg(&self, f: FileIdx) -> bool {
        self.is_pkg[f as usize]
    }

    pub fn packages(&self) -> usize {
        self.pkgs.len()
    }

    /// The child `seg` of the folder `base`: a package, a module, or a
    /// namespace folder, in that order (a package wins over a module).
    pub fn child(&self, base: &str, seg: &str) -> Option<M> {
        if seg.is_empty() {
            return None;
        }
        let p = join(base, seg);
        if let Some(&f) = self.pkgs.get(&p) {
            return Some(M::File(f));
        }
        if let Some(&f) = self.mods.get(&p) {
            return Some(M::File(f));
        }
        if self.dirs.contains(&p) {
            return Some(M::Ns(p));
        }
        None
    }

    /// The submodule `seg` of `m`, if `m` is a package.
    pub fn step(&self, m: &M, seg: &str) -> Option<M> {
        match m {
            M::Ns(d) => self.child(d, seg),
            M::File(f) if self.is_pkg(*f) => self.child(self.dir_of(*f), seg),
            M::File(_) => None,
        }
    }

    /// The deepest root holding the file in folder `dir`.
    fn own_root(&self, dir: &str) -> usize {
        self.roots
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.is_empty()
                    || dir == r.as_str()
                    || dir
                        .strip_prefix(r.as_str())
                        .is_some_and(|x| x.starts_with('/'))
            })
            .max_by_key(|(_, r)| r.len())
            .map_or(0, |(i, _)| i)
    }

    /// `a.b.c` from file `from`, under every root. A match under the file's
    /// own root wins, else the shortest root path; more than one distinct
    /// match is Likely.
    pub fn absolute(&self, from: FileIdx, segs: &[&str]) -> ModRes {
        let none = |outside| ModRes {
            target: None,
            likely: false,
            outside,
        };
        let Some(first) = segs.first() else {
            return none(false);
        };
        let mut found: Vec<(usize, M)> = Vec::new();
        let mut any_first = false;
        for (ri, r) in self.roots.iter().enumerate() {
            let Some(mut cur) = self.child(r, first) else {
                continue;
            };
            any_first = true;
            let mut ok = true;
            for s in &segs[1..] {
                match self.step(&cur, s) {
                    Some(n) => cur = n,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                found.push((ri, cur));
            }
        }
        if found.is_empty() {
            return none(!any_first);
        }
        let own = self.own_root(self.dir_of(from));
        let mut distinct: Vec<&M> = Vec::new();
        for (_, m) in &found {
            if !distinct.contains(&m) {
                distinct.push(m);
            }
        }
        let pick = found
            .iter()
            .find(|(ri, _)| *ri == own)
            .unwrap_or(&found[0])
            .1
            .clone();
        ModRes {
            target: Some(pick),
            likely: distinct.len() > 1,
            outside: false,
        }
    }

    /// A relative import: `level` dots (1 is the file's own folder), then
    /// `segs`.
    pub fn relative(&self, from: FileIdx, level: u8, segs: &[&str]) -> ModRes {
        let none = ModRes {
            target: None,
            likely: false,
            outside: false,
        };
        let mut base = self.dir_of(from);
        for _ in 1..level {
            match parent(base) {
                Some(up) => base = up,
                None => return none,
            }
        }
        let Some(first) = segs.first() else {
            let target = match self.pkgs.get(base) {
                Some(&f) => Some(M::File(f)),
                None if self.dirs.contains(base) => Some(M::Ns(base.to_owned())),
                None => None,
            };
            return ModRes { target, ..none };
        };
        let Some(mut cur) = self.child(base, first) else {
            return none;
        };
        for s in &segs[1..] {
            match self.step(&cur, s) {
                Some(n) => cur = n,
                None => return none,
            }
        }
        ModRes {
            target: Some(cur),
            ..none
        }
    }
}

/// Source folders a `pyproject.toml` names, relative to its folder:
/// `[tool.setuptools.package-dir]` (`"" = "src"`),
/// `[tool.setuptools.packages.find] where`, and `[tool.poetry] packages`
/// entries with `from`. The file is only read, never run.
fn pyproject_dirs(text: &str) -> Vec<String> {
    let Ok(t) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let get = |t: &toml::Table, path: &[&str]| -> Option<toml::Value> {
        let mut cur = toml::Value::Table(t.clone());
        for k in path {
            cur = cur.get(k)?.clone();
        }
        Some(cur)
    };
    if let Some(toml::Value::Table(d)) = get(&t, &["tool", "setuptools", "package-dir"])
        && let Some(v) = d.get("").and_then(|v| v.as_str())
    {
        out.push(v.to_owned());
    }
    if let Some(toml::Value::Array(w)) =
        get(&t, &["tool", "setuptools", "packages", "find", "where"])
    {
        out.extend(w.iter().filter_map(|v| v.as_str()).map(str::to_owned));
    }
    if let Some(toml::Value::Array(ps)) = get(&t, &["tool", "poetry", "packages"]) {
        out.extend(
            ps.iter()
                .filter_map(|p| p.get("from").and_then(|v| v.as_str()))
                .map(str::to_owned),
        );
    }
    out.iter()
        .map(|d| d.trim_matches('/').trim_start_matches("./").to_owned())
        .filter(|d| d != ".")
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pyproject_source_folders() {
        let t = r#"
[tool.setuptools.package-dir]
"" = "lib"
[tool.setuptools.packages.find]
where = ["src", "./extra/"]
[tool.poetry]
packages = [{ include = "x", from = "py" }, { include = "y" }]
"#;
        assert_eq!(pyproject_dirs(t), ["lib", "src", "extra", "py"]);
        assert!(pyproject_dirs("not toml [").is_empty());
    }

    #[test]
    fn parent_walks_up() {
        assert_eq!(parent("a/b"), Some("a"));
        assert_eq!(parent("a"), Some(""));
        assert_eq!(parent(""), None);
    }
}
