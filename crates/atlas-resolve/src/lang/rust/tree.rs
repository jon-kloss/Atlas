//! The module tree of each crate and name lookup in it.
//!
//! A module is a file (`mod a;` gives `a.rs` or `a/mod.rs`), an inline
//! `mod a { ... }` inside a file, or, for files only reachable through a
//! `mod` hidden inside a macro, a module inferred from the file's path
//! (open question Q24). Names in a module are its items (top-level symbols
//! of its file under its prefix), its child modules, its `use` leaves and
//! its globs, and, when none of those has the name, a type known only by
//! its `impl` blocks in the module's file (a type defined inside a macro
//! invocation, such as `pin_project! { struct F }`, is not a symbol; bug
//! #395). An inline module and the `use` items in it are placed by the
//! module's lines ([`atlas_core::FileRefs::modules`]). Lookup follows `use` and `pub use` chains through other
//! modules; a stack of (module, name) pairs and a depth bound stop cycles.

use std::collections::{BTreeMap, HashMap, VecDeque};

use atlas_core::refs::module_path_at as span_prefix;
use atlas_core::{ImportForm, Lang, RepoPath, SymbolKind};

use super::crates::{CrateKind, Crates, Extern, join, text};
use crate::core::{FileIdx, FileInput, Repo, SymRef};

/// Index of a module in [`Tree::modules`].
pub(crate) type ModId = u32;

/// The deepest chain of `use`, re-export and glob hops followed.
const MAX_DEPTH: usize = 24;

/// What a name or path leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Def {
    Mod(ModId),
    Sym(SymRef),
    /// A type with no symbol, known by the methods of its `impl` blocks in
    /// one file: index into [`Tree::impl_types`].
    Impls(u32),
    /// Out of the workspace: the standard library or a crate from a registry.
    Outside,
}

/// One `use` leaf or glob of a module.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Use {
    /// The name it binds; empty for a glob.
    pub local: String,
    /// The full path, leaf included (`["crate", "a", "B"]`). A leading empty
    /// segment is a `::` path (an extern crate).
    pub path: Vec<String>,
    /// The enclosing symbol of a `use` inside a function body.
    pub scope: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Module {
    pub krate: usize,
    pub parent: Option<ModId>,
    /// The file holding the module, `None` for an inferred folder with no
    /// `mod.rs`.
    pub file: Option<FileIdx>,
    /// Folder where `mod x;` in this module looks for `x.rs`.
    pub dir: String,
    pub children: BTreeMap<String, ModId>,
    /// Short name to symbol indexes of `file`.
    pub items: HashMap<String, Vec<u32>>,
    pub uses: Vec<Use>,
    pub globs: Vec<Use>,
    /// Type names of `impl` blocks in `file` at this module whose type is
    /// no item here, to their index in [`Tree::impl_types`].
    pub impl_only: HashMap<String, u32>,
    /// For an inline module, a module inferred from a file at its path,
    /// whose names it falls back to.
    pub shadow: Option<ModId>,
    /// Inferred from the file path, not declared by a visible `mod`.
    pub inferred: bool,
}

/// Every crate's module tree.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Tree {
    pub crates: Crates,
    pub modules: Vec<Module>,
    /// Per crate, its root module.
    pub crate_root: Vec<ModId>,
    /// Per file, its file modules (one per crate it belongs to), in crate
    /// order.
    pub file_mods: Vec<Vec<ModId>>,
    /// (type short name, method name) to methods defined in `impl` blocks
    /// whose type is not in the same file.
    pub impls: HashMap<(String, String), Vec<SymRef>>,
    /// Types with no symbol: the file, the type name and the indexes of the
    /// methods of its `impl` blocks there ([`Def::Impls`]).
    pub impl_types: Vec<(FileIdx, String, Vec<u32>)>,
    /// Files whose module was inferred from their path.
    pub inferred_files: usize,
    /// Per declaring file, the files whose module was inferred under it.
    pub path_mods: BTreeMap<FileIdx, Vec<FileIdx>>,
    /// Files in no tree, given a module with no parent.
    pub detached_files: usize,
}

/// Split a qualified name or path on `::` outside `<...>`.
pub(crate) fn segments(q: &str) -> Vec<&str> {
    let b = q.as_bytes();
    let (mut depth, mut start, mut i) = (0i32, 0usize, 0usize);
    let mut out = Vec::new();
    while i < b.len() {
        match b[i] {
            b'<' => depth += 1,
            b'>' if depth > 0 => depth -= 1,
            b':' if depth == 0 && b.get(i + 1) == Some(&b':') => {
                out.push(&q[start..i]);
                i += 2;
                start = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&q[start..]);
    out
}

/// The type an `impl` names in a qualified segment: `Foo` for `Foo`,
/// `<Foo as Trait>`, `Foo<T>`, `a::Foo`.
pub(crate) fn impl_type(seg: &str) -> &str {
    let s = impl_path(seg);
    s.rsplit("::").next().unwrap_or(s).trim()
}

/// The type path an `impl` names in a qualified segment, without generics:
/// `a::Foo` for `<a::Foo<T> as Trait>`.
fn impl_path(seg: &str) -> &str {
    let s = seg
        .strip_prefix('<')
        .and_then(|s| s.split(" as ").next())
        .unwrap_or(seg);
    s.split('<').next().unwrap_or(s)
}

/// The inline-module prefix of root symbol `s` (no parent): its qualified
/// name without the last segment, and for a method of an `impl` whose type
/// is elsewhere, without the type too.
fn root_prefix(s: &crate::core::SymbolIn) -> String {
    let segs = segments(&s.qualified);
    let drop = if s.kind == SymbolKind::Method { 2 } else { 1 };
    segs[..segs.len().saturating_sub(drop)].join("::")
}

/// The symbol at the root of `s`'s parent chain.
pub(crate) fn root_of(f: &FileInput, mut s: u32) -> u32 {
    for _ in 0..=f.symbols.len() {
        match f.symbols[s as usize].parent {
            Some(p) if (p as usize) < f.symbols.len() => s = p,
            _ => break,
        }
    }
    s
}

/// The inline prefix for code of `f` at `scope`, or, with no scope, at
/// `line`: the inline modules holding the line. A file with no inline
/// module lines (input not from the parser) takes the prefix of the next
/// root symbol after the line, an approximation.
pub(crate) fn prefix_at(f: &FileInput, scope: Option<u32>, line: u32) -> String {
    if let Some(s) = scope.filter(|&s| (s as usize) < f.symbols.len()) {
        return root_prefix(&f.symbols[root_of(f, s) as usize]);
    }
    if !f.refs.modules.is_empty() {
        return span_prefix(&f.refs.modules, line);
    }
    f.symbols
        .iter()
        .filter(|s| s.parent.is_none() && s.start_line > line)
        .min_by_key(|s| s.start_line)
        .map(root_prefix)
        .unwrap_or_default()
}

/// Whether line `l` of `f` is inside a function or method body.
fn in_function(f: &FileInput, l: u32) -> bool {
    f.symbols.iter().any(|s| {
        matches!(s.kind, SymbolKind::Function | SymbolKind::Method)
            && s.start_line < l
            && l <= s.end_line
    })
}

fn is_type(k: SymbolKind) -> bool {
    matches!(
        k,
        SymbolKind::Struct
            | SymbolKind::Enum
            | SymbolKind::Trait
            | SymbolKind::Type
            | SymbolKind::Class
            | SymbolKind::Interface
    )
}

/// The crates of the standard distribution: always outside.
fn is_std(name: &str) -> bool {
    matches!(name, "std" | "core" | "alloc" | "proc_macro" | "test")
}

impl Tree {
    /// Build every crate's tree for `repo`.
    pub(crate) fn build(repo: &Repo, crates: Crates) -> Tree {
        let mut t = Tree {
            file_mods: vec![Vec::new(); repo.files().len()],
            crates,
            ..Tree::default()
        };
        // Every crate's declared tree first, so a file a binary declares is
        // never inferred into the library.
        for k in 0..t.crates.crates.len() {
            let root = t.crates.crates[k].root;
            let path = text(repo.file(root).path).unwrap_or_default().to_owned();
            let dir = path.rfind('/').map_or("", |i| &path[..i]).to_owned();
            let m = t.new_module(repo, k, None, Some(root), dir, false);
            t.crate_root.push(m);
            t.walk(repo, m);
        }
        // Inferred modules: Rust files of the package under the library's
        // folder (or a binary's, without a library) that no `mod` reached.
        for k in 0..t.crates.crates.len() {
            let kind = t.crates.crates[k].kind;
            let pkg = t.crates.crates[k].package;
            let has_lib = t
                .crates
                .crates
                .iter()
                .any(|c| c.package == pkg && c.kind == CrateKind::Lib);
            let infer = kind == CrateKind::Lib || (kind == CrateKind::Bin && !has_lib);
            if !infer || (kind == CrateKind::Bin && t.crates.crates[k].root != t.main_of(repo, pkg))
            {
                continue;
            }
            let m = t.crate_root[k];
            let dir = t.modules[m as usize].dir.clone();
            let mut cands: Vec<(usize, FileIdx, Vec<String>)> = Vec::new();
            for &i in &t.crates.files[pkg] {
                if !t.file_mods[i as usize].is_empty() {
                    continue;
                }
                let Some(p) = text(repo.file(i).path) else {
                    continue;
                };
                let Some(rel) = (if dir.is_empty() {
                    Some(p)
                } else {
                    p.strip_prefix(dir.as_str())
                        .and_then(|r| r.strip_prefix('/'))
                }) else {
                    continue;
                };
                if rel.starts_with("bin/") {
                    continue;
                }
                let Some(stem) = rel.strip_suffix(".rs") else {
                    continue;
                };
                let mut segs: Vec<String> = stem.split('/').map(str::to_owned).collect();
                if segs.last().is_some_and(|s| s == "mod") {
                    segs.pop();
                }
                if segs.is_empty() || segs.iter().any(|s| !is_ident(s)) {
                    continue;
                }
                cands.push((segs.len(), i, segs));
            }
            cands.sort();
            for (_, f, segs) in cands {
                // Reached meanwhile by a `mod` in an inferred module.
                if !t.file_mods[f as usize].is_empty() {
                    continue;
                }
                let mut cur = m;
                for (n, seg) in segs.iter().enumerate() {
                    let last = n + 1 == segs.len();
                    let next = match t.modules[cur as usize].children.get(seg) {
                        // An inline module of that name already: the file
                        // (typically reached by a `#[path]` module that a
                        // glob in the inline one re-exports, which is not
                        // followed) shadows it.
                        Some(&c)
                            if last
                                && t.modules[c as usize].file.is_some()
                                && t.modules[c as usize].file == t.modules[cur as usize].file
                                && t.modules[c as usize].shadow.is_none() =>
                        {
                            let d = join(&t.modules[cur as usize].dir, seg).unwrap_or_default();
                            let s = t.new_module(repo, k, Some(cur), None, d, true);
                            t.modules[c as usize].shadow = Some(s);
                            s
                        }
                        Some(&c) => c,
                        None => {
                            let d = join(&t.modules[cur as usize].dir, seg).unwrap_or_default();
                            let c = t.new_module(repo, k, Some(cur), None, d, true);
                            t.modules[cur as usize].children.insert(seg.clone(), c);
                            c
                        }
                    };
                    cur = next;
                    if last && t.modules[cur as usize].file.is_none() {
                        t.attach(repo, cur, f);
                        t.inferred_files += 1;
                        // The `mod` edge comes from the nearest enclosing
                        // module with a file, at Likely.
                        let mut up = t.modules[cur as usize].parent;
                        while let Some(p) = up {
                            if let Some(pf) = t.modules[p as usize].file {
                                t.path_mods.entry(pf).or_default().push(f);
                                break;
                            }
                            up = t.modules[p as usize].parent;
                        }
                        t.walk(repo, cur);
                    }
                }
            }
        }
        t.detach_rest(repo);
        t.index_impls(repo);
        t
    }

    /// Rust files of a package that no tree reached (a `#[path]` module, a
    /// file no target uses): a module of their own, with no parent, in the
    /// package's first crate, so `crate::` and extern crate paths in them
    /// still resolve.
    fn detach_rest(&mut self, repo: &Repo) {
        for (i, f) in repo.files().iter().enumerate() {
            if f.lang != Lang::Rust || !self.file_mods[i].is_empty() {
                continue;
            }
            let Some(p) = text(f.path) else { continue };
            // The crate whose root folder holds the file most closely (a
            // test crate for `tests/support/x.rs`), else the package's first.
            let Some(n) = self.crates.file_pkg[i] else {
                continue;
            };
            let k = self
                .crates
                .crates
                .iter()
                .enumerate()
                .filter(|(_, c)| c.package == n)
                .map(|(k, c)| {
                    let root = text(repo.file(c.root).path).unwrap_or_default();
                    let d = root.rfind('/').map_or("", |j| &root[..j]);
                    let holds = d.is_empty() || p.starts_with(&format!("{d}/"));
                    (k, if holds { d.len() + 1 } else { 0 })
                })
                .max_by_key(|&(k, depth)| (depth, std::cmp::Reverse(k)))
                .map(|(k, _)| k);
            let Some(k) = k else { continue };
            let dir = match p.strip_suffix("/mod.rs") {
                Some(d) => d.to_owned(),
                None => p.strip_suffix(".rs").unwrap_or(p).to_owned(),
            };
            let m = self.new_module(repo, k, None, Some(i as FileIdx), dir, false);
            self.detached_files += 1;
            self.walk(repo, m);
        }
    }

    /// `src/main.rs` of a package, or `u32::MAX`.
    fn main_of(&self, repo: &Repo, pkg: usize) -> FileIdx {
        let dir = &self.crates.packages[pkg].dir;
        join(dir, "src/main.rs")
            .and_then(|p| RepoPath::from_bytes(p).ok())
            .and_then(|p| repo.file_index(&p))
            .unwrap_or(FileIdx::MAX)
    }

    #[allow(clippy::too_many_arguments)]
    fn new_module(
        &mut self,
        repo: &Repo,
        krate: usize,
        parent: Option<ModId>,
        file: Option<FileIdx>,
        dir: String,
        inferred: bool,
    ) -> ModId {
        let id = self.modules.len() as ModId;
        self.modules.push(Module {
            krate,
            parent,
            file: None,
            dir,
            children: BTreeMap::new(),
            items: HashMap::new(),
            uses: Vec::new(),
            globs: Vec::new(),
            impl_only: HashMap::new(),
            shadow: None,
            inferred,
        });
        if let Some(f) = file {
            self.attach(repo, id, f);
        }
        id
    }

    /// Make `f` the file of file module `m`: its inline modules, items and
    /// `use` leaves. `mod x;` children are found by [`Tree::walk`].
    fn attach(&mut self, repo: &Repo, m: ModId, f: FileIdx) {
        let fi = repo.file(f);
        self.modules[m as usize].file = Some(f);
        self.file_mods[f as usize].push(m);
        let krate = self.modules[m as usize].krate;
        let dir = self.modules[m as usize].dir.clone();
        let inferred = self.modules[m as usize].inferred;
        // Inline modules from the prefixes of root items, and the items.
        let mut seen: HashMap<(&str, u8), ()> = HashMap::new();
        for (i, s) in fi.symbols.iter().enumerate() {
            let first = seen
                .insert((s.qualified.as_str(), s.kind.value()), ())
                .is_none();
            if s.parent.is_some() || s.kind == SymbolKind::Method || !first {
                continue;
            }
            let prefix = root_prefix(s);
            let im = self.inline(m, &prefix, krate, &dir, inferred, true);
            self.modules[im as usize]
                .items
                .entry(s.name.clone())
                .or_default()
                .push(i as u32);
        }
        // Inline modules by their lines, also those with no item (only
        // `use` items, like `mod sync { pub use a::B; }`). One inside a
        // function body is not a module of the tree.
        for span in &fi.refs.modules {
            if is_ident(&span.name) && !in_function(fi, span.line) {
                let prefix = span_prefix(&fi.refs.modules, span.line);
                self.inline(m, &prefix, krate, &dir, inferred, true);
            }
        }
        // `impl T` methods whose type `T` is no item of their module (a type
        // made inside a macro invocation).
        for (i, s) in fi.symbols.iter().enumerate() {
            if s.kind != SymbolKind::Method || s.parent.is_some() {
                continue;
            }
            let segs = segments(&s.qualified);
            if segs.len() < 2 {
                continue;
            }
            let seg = segs[segs.len() - 2];
            let ty = impl_type(seg);
            // `impl Trait for other::T` and `impl Trait for Box<T>` name a
            // type from elsewhere; `impl<T> Trait for T` a generic.
            if !is_ident(ty)
                || impl_path(seg).contains("::")
                || super::is_prelude(ty)
                || (ty.len() == 1 && ty.starts_with(|c: char| c.is_ascii_uppercase()))
            {
                continue;
            }
            let prefix = root_prefix(s);
            let im = self.inline(m, &prefix, krate, &dir, inferred, false);
            if self.modules[im as usize].file != Some(f)
                || self.modules[im as usize].items.contains_key(ty)
            {
                continue;
            }
            let next = self.impl_types.len() as u32;
            let k = *self.modules[im as usize]
                .impl_only
                .entry(ty.to_owned())
                .or_insert(next);
            if k == next {
                self.impl_types.push((f, ty.to_owned(), Vec::new()));
            }
            self.impl_types[k as usize].2.push(i as u32);
        }
        let has_inline = self.modules[m as usize]
            .children
            .values()
            .any(|&c| self.modules[c as usize].file == Some(f));
        for imp in &fi.refs.imports {
            let im = if has_inline {
                let prefix = prefix_at(fi, imp.scope, imp.line);
                self.inline(m, &prefix, krate, &dir, inferred, false)
            } else {
                m
            };
            let path: Vec<String> = if imp.module.is_empty() {
                Vec::new()
            } else {
                imp.module.split("::").map(str::to_owned).collect()
            };
            match imp.form {
                ImportForm::Glob => {
                    self.modules[im as usize].globs.push(Use {
                        local: String::new(),
                        path,
                        scope: imp.scope,
                    });
                }
                ImportForm::ReExport if imp.names.is_empty() => {
                    self.modules[im as usize].globs.push(Use {
                        local: String::new(),
                        path,
                        scope: imp.scope,
                    });
                }
                ImportForm::Named | ImportForm::ReExport => {
                    for n in &imp.names {
                        let mut p = path.clone();
                        p.push(n.name.clone());
                        let local = n.alias.clone().unwrap_or_else(|| n.name.clone());
                        if local == "_" {
                            continue;
                        }
                        self.modules[im as usize].uses.push(Use {
                            local,
                            path: p,
                            scope: imp.scope,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    /// The inline module at `prefix` under file module `m`, created when
    /// `create` (from an item's qualified name), else the deepest existing.
    #[allow(clippy::too_many_arguments)]
    fn inline(
        &mut self,
        m: ModId,
        prefix: &str,
        krate: usize,
        dir: &str,
        inferred: bool,
        create: bool,
    ) -> ModId {
        if prefix.is_empty() {
            return m;
        }
        let file = self.modules[m as usize].file;
        let mut cur = m;
        let mut d = dir.to_owned();
        for seg in prefix.split("::") {
            d = join(&d, seg).unwrap_or_default();
            match self.modules[cur as usize].children.get(seg) {
                Some(&c) if self.modules[c as usize].file == file => cur = c,
                Some(_) => return cur,
                None if create && is_ident(seg) => {
                    let id = self.modules.len() as ModId;
                    self.modules.push(Module {
                        krate,
                        parent: Some(cur),
                        file,
                        dir: d.clone(),
                        children: BTreeMap::new(),
                        items: HashMap::new(),
                        uses: Vec::new(),
                        globs: Vec::new(),
                        impl_only: HashMap::new(),
                        shadow: None,
                        inferred,
                    });
                    self.modules[cur as usize]
                        .children
                        .insert(seg.to_owned(), id);
                    cur = id;
                }
                None => return cur,
            }
        }
        cur
    }

    /// Follow `mod x;` declarations from module `start`, breadth first.
    fn walk(&mut self, repo: &Repo, start: ModId) {
        let mut queue = VecDeque::from([start]);
        while let Some(m) = queue.pop_front() {
            let Some(f) = self.modules[m as usize].file else {
                continue;
            };
            let fi = repo.file(f);
            let krate = self.modules[m as usize].krate;
            let inferred = self.modules[m as usize].inferred;
            for imp in &fi.refs.imports {
                if imp.form != ImportForm::ModDecl || !is_ident(&imp.module) {
                    continue;
                }
                let prefix = prefix_at(fi, imp.scope, imp.line);
                let dir = self.modules[m as usize].dir.clone();
                let owner = self.inline(m, &prefix, krate, &dir, inferred, false);
                // Only the modules of this file: a `mod` in a file reached
                // twice in one crate is handled once.
                if self.modules[owner as usize].file != Some(f)
                    || self.modules[owner as usize]
                        .children
                        .contains_key(&imp.module)
                {
                    continue;
                }
                let odir = self.modules[owner as usize].dir.clone();
                let base = join(&odir, &imp.module).unwrap_or_default();
                let found = [format!("{base}.rs"), format!("{base}/mod.rs")]
                    .into_iter()
                    .filter_map(|p| RepoPath::from_bytes(p).ok())
                    .find_map(|p| repo.file_index(&p));
                let Some(child) = found else { continue };
                if self.file_mods[child as usize]
                    .iter()
                    .any(|&c| self.modules[c as usize].krate == krate)
                {
                    continue;
                }
                let c = self.new_module(repo, krate, Some(owner), Some(child), base, inferred);
                self.modules[owner as usize]
                    .children
                    .insert(imp.module.clone(), c);
                queue.push_back(c);
            }
        }
    }

    /// Methods of `impl` blocks whose type is defined in another file.
    fn index_impls(&mut self, repo: &Repo) {
        for (fi, f) in repo.files().iter().enumerate() {
            if f.lang != Lang::Rust {
                continue;
            }
            for (si, s) in f.symbols.iter().enumerate() {
                if s.kind != SymbolKind::Method || s.parent.is_some() {
                    continue;
                }
                let segs = segments(&s.qualified);
                if segs.len() < 2 {
                    continue;
                }
                let ty = impl_type(segs[segs.len() - 2]);
                let v = self
                    .impls
                    .entry((ty.to_owned(), s.name.clone()))
                    .or_default();
                let r = SymRef {
                    file: fi as FileIdx,
                    sym: si as u32,
                };
                if !v
                    .iter()
                    .any(|x| repo.symbol(*x).qualified == s.qualified && x.file == r.file)
                {
                    v.push(r);
                }
            }
        }
    }

    /// The module code of file `f` at `scope` (or `line`) belongs to, in
    /// the file's first crate.
    pub(crate) fn module_of(
        &self,
        f: &FileInput,
        idx: FileIdx,
        scope: Option<u32>,
        line: u32,
    ) -> Option<ModId> {
        let m = *self.file_mods.get(idx as usize)?.first()?;
        // Most files have no inline module: skip the prefix search.
        if !self.modules[m as usize]
            .children
            .values()
            .any(|&c| self.modules[c as usize].file == Some(idx))
        {
            return Some(m);
        }
        let prefix = prefix_at(f, scope, line);
        let mut cur = m;
        if !prefix.is_empty() {
            for seg in prefix.split("::") {
                match self.modules[cur as usize].children.get(seg) {
                    Some(&c) if self.modules[c as usize].file == Some(idx) => cur = c,
                    _ => break,
                }
            }
        }
        Some(cur)
    }

    fn package_of(&self, m: ModId) -> &super::crates::Package {
        let k = self.modules[m as usize].krate;
        &self.crates.packages[self.crates.crates[k].package]
    }

    fn crate_root_of(&self, m: ModId) -> ModId {
        self.crate_root[self.modules[m as usize].krate]
    }

    /// A crate name in the extern prelude of `m`'s crate.
    fn extern_crate(&self, m: ModId, name: &str) -> Option<Def> {
        let k = self.modules[m as usize].krate;
        match self.crates.externs[k].get(name) {
            Some(Extern::Crate(c)) => Some(Def::Mod(self.crate_root[*c])),
            Some(Extern::Outside) => Some(Def::Outside),
            None if is_std(name) => Some(Def::Outside),
            None => None,
        }
    }

    /// What `name` means in module `m`: its items and child modules, then
    /// its `use` leaves, then its globs.
    pub(crate) fn lookup(
        &self,
        repo: &Repo,
        m: ModId,
        name: &str,
        stack: &mut Vec<(ModId, String)>,
    ) -> Vec<Def> {
        if stack.len() >= MAX_DEPTH || stack.iter().any(|(x, n)| *x == m && n == name) {
            return Vec::new();
        }
        stack.push((m, name.to_owned()));
        let md = &self.modules[m as usize];
        let mut out = Vec::new();
        if let (Some(f), Some(items)) = (md.file, md.items.get(name)) {
            out.extend(items.iter().map(|&s| Def::Sym(SymRef { file: f, sym: s })));
        }
        if let Some(&c) = md.children.get(name) {
            out.push(Def::Mod(c));
        }
        for u in md
            .uses
            .iter()
            .filter(|u| u.scope.is_none() && u.local == name)
        {
            out.extend(self.path(repo, m, &u.path, stack));
        }
        if out.is_empty() {
            let mut outside = false;
            for g in md.globs.iter().filter(|g| g.scope.is_none()) {
                for d in self.path(repo, m, &g.path, stack) {
                    match d {
                        Def::Mod(gm) => out.extend(self.lookup(repo, gm, name, stack)),
                        Def::Outside => outside = true,
                        Def::Sym(_) | Def::Impls(_) => {}
                    }
                }
            }
            // A type made in a macro: no item, but `impl` blocks here.
            if out.is_empty()
                && let Some(&k) = md.impl_only.get(name)
            {
                out.push(Def::Impls(k));
            }
            if out.is_empty()
                && let Some(sm) = md.shadow
            {
                out.extend(self.lookup(repo, sm, name, stack));
            }
            // Found nowhere in the workspace, and a glob from outside it
            // (`use std::io::prelude::*`) may bring it.
            if out.is_empty() && outside {
                out.push(Def::Outside);
            }
        }
        stack.pop();
        dedup(out)
    }

    /// The first segment of a path in `m`, seeing the function-level `use`
    /// leaves visible at `scope` of file `f` first.
    pub(crate) fn first(
        &self,
        repo: &Repo,
        m: ModId,
        name: &str,
        scope: Option<(&FileInput, u32)>,
        stack: &mut Vec<(ModId, String)>,
    ) -> Vec<Def> {
        let md = &self.modules[m as usize];
        if let Some((f, s)) = scope {
            let chain = scope_chain(f, s);
            let mut out = Vec::new();
            for u in md
                .uses
                .iter()
                .filter(|u| u.local == name && u.scope.is_some_and(|x| chain.contains(&x)))
            {
                out.extend(self.path(repo, m, &u.path, stack));
            }
            if out.is_empty() {
                for g in md
                    .globs
                    .iter()
                    .filter(|g| g.scope.is_some_and(|x| chain.contains(&x)))
                {
                    for d in self.path(repo, m, &g.path, stack) {
                        if let Def::Mod(gm) = d {
                            out.extend(self.lookup(repo, gm, name, stack));
                        }
                    }
                }
            }
            if !out.is_empty() {
                return dedup(out);
            }
        }
        let out = self.lookup(repo, m, name, stack);
        if !out.is_empty() {
            return out;
        }
        if let Some(d) = self.extern_crate(m, name) {
            return vec![d];
        }
        // Edition 2015 paths start at the crate root.
        let root = self.crate_root_of(m);
        if root != m && self.package_of(m).edition_2015 {
            return self.lookup(repo, root, name, stack);
        }
        Vec::new()
    }

    /// Resolve a whole path in module `m`.
    pub(crate) fn path(
        &self,
        repo: &Repo,
        m: ModId,
        segs: &[String],
        stack: &mut Vec<(ModId, String)>,
    ) -> Vec<Def> {
        self.path_from(repo, m, segs, None, stack)
    }

    pub(crate) fn path_from(
        &self,
        repo: &Repo,
        m: ModId,
        segs: &[String],
        scope: Option<(&FileInput, u32)>,
        stack: &mut Vec<(ModId, String)>,
    ) -> Vec<Def> {
        let Some(head) = segs.first() else {
            return Vec::new();
        };
        let (mut cur, rest) = match head.as_str() {
            "crate" | "$crate" => (vec![Def::Mod(self.crate_root_of(m))], &segs[1..]),
            "self" => (vec![Def::Mod(m)], &segs[1..]),
            "super" => match self.modules[m as usize].parent {
                Some(p) => (vec![Def::Mod(p)], &segs[1..]),
                None => return Vec::new(),
            },
            "" => match segs.get(1).and_then(|n| self.extern_crate(m, n)) {
                Some(d) => (vec![d], &segs[2.min(segs.len())..]),
                None => return Vec::new(),
            },
            "Self" => return Vec::new(),
            h => {
                let mut d = self.first(repo, m, h, scope, stack);
                // A package whose manifest was not read: an unknown leading
                // segment of a longer path is taken for an outside crate.
                if d.is_empty() && segs.len() > 1 && !self.package_of(m).read && is_ident(h) {
                    d.push(Def::Outside);
                }
                (d, &segs[1..])
            }
        };
        for seg in rest {
            let mut next = Vec::new();
            for d in &cur {
                match *d {
                    Def::Mod(x) => match seg.as_str() {
                        "super" => next.extend(self.modules[x as usize].parent.map(Def::Mod)),
                        "self" => next.push(Def::Mod(x)),
                        _ => next.extend(self.lookup(repo, x, seg, stack)),
                    },
                    Def::Sym(t) if is_type(repo.symbol(t).kind) => {
                        next.extend(self.assoc(repo, t, seg));
                    }
                    Def::Sym(_) => {}
                    Def::Impls(k) => next.extend(self.impls_assoc(repo, k, seg)),
                    Def::Outside => next.push(Def::Outside),
                }
            }
            cur = dedup(next);
            if cur.is_empty() {
                break;
            }
        }
        cur
    }

    /// For code inside `impl T` of file `f` where `T` is a type with no
    /// symbol ([`Def::Impls`]): that type, so `Self::m` finds `m`. `None`
    /// when the code is not in such an `impl`.
    pub(crate) fn impl_only_of(
        &self,
        f: &FileInput,
        idx: FileIdx,
        scope: Option<u32>,
    ) -> Option<u32> {
        let s = scope.filter(|&s| (s as usize) < f.symbols.len())?;
        let root = &f.symbols[root_of(f, s) as usize];
        if root.kind != SymbolKind::Method || root.parent.is_some() {
            return None;
        }
        let segs = segments(&root.qualified);
        let ty = impl_type(segs.get(segs.len().checked_sub(2)?)?);
        let m = self.module_of(f, idx, Some(s), root.start_line)?;
        self.modules[m as usize].impl_only.get(ty).copied()
    }

    /// The methods named `name` of the symbol-less type `impl_types[k]`:
    /// those of its `impl` blocks in its file, else of `impl` blocks of a
    /// type of that name elsewhere in the file's unit.
    pub(crate) fn impls_assoc(&self, repo: &Repo, k: u32, name: &str) -> Vec<Def> {
        let Some((file, ty, methods)) = self.impl_types.get(k as usize) else {
            return Vec::new();
        };
        let f = repo.file(*file);
        let own: Vec<Def> = methods
            .iter()
            .filter(|&&i| f.symbols.get(i as usize).is_some_and(|s| s.name == name))
            .map(|&i| {
                Def::Sym(SymRef {
                    file: *file,
                    sym: i,
                })
            })
            .collect();
        if !own.is_empty() {
            return own;
        }
        self.impls
            .get(&(ty.clone(), name.to_owned()))
            .into_iter()
            .flatten()
            .filter(|r| repo.file(r.file).unit == f.unit)
            .map(|&r| Def::Sym(r))
            .collect()
    }

    /// An associated item `name` of type `t`: a member in its own file,
    /// else methods of `impl` blocks elsewhere in its unit; for an enum with
    /// neither, a variant (the enum itself).
    pub(crate) fn assoc(&self, repo: &Repo, t: SymRef, name: &str) -> Vec<Def> {
        let f = repo.file(t.file);
        let own: Vec<Def> = f
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.parent == Some(t.sym) && s.name == name)
            .map(|(i, _)| {
                Def::Sym(SymRef {
                    file: t.file,
                    sym: i as u32,
                })
            })
            .collect();
        if !own.is_empty() {
            return dedup(own);
        }
        let ty = repo.symbol(t);
        if let Some(v) = self.impls.get(&(ty.name.clone(), name.to_owned())) {
            let same: Vec<Def> = v
                .iter()
                .filter(|r| repo.file(r.file).unit == f.unit)
                .map(|&r| Def::Sym(r))
                .collect();
            if !same.is_empty() {
                return same;
            }
        }
        if ty.kind == SymbolKind::Enum {
            return vec![Def::Sym(t)];
        }
        Vec::new()
    }
}

/// The scope `s` and its parents.
fn scope_chain(f: &FileInput, s: u32) -> Vec<u32> {
    let mut v = Vec::new();
    let mut cur = Some(s);
    while let Some(c) = cur.filter(|&c| (c as usize) < f.symbols.len()) {
        if v.contains(&c) {
            break;
        }
        v.push(c);
        cur = f.symbols[c as usize].parent;
    }
    v
}

fn dedup(mut v: Vec<Def>) -> Vec<Def> {
    let mut seen = Vec::with_capacity(v.len());
    v.retain(|d| {
        if seen.contains(d) {
            false
        } else {
            seen.push(*d);
            true
        }
    });
    v
}

/// A plain Rust identifier (a module name).
pub(crate) fn is_ident(s: &str) -> bool {
    let s = s.strip_prefix("r#").unwrap_or(s);
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_keep_angle_brackets() {
        assert_eq!(segments("a::b::C"), ["a", "b", "C"]);
        assert_eq!(segments("<Foo as a::T>::bar"), ["<Foo as a::T>", "bar"]);
        assert_eq!(segments("x"), ["x"]);
    }

    #[test]
    fn impl_types() {
        assert_eq!(impl_type("Foo"), "Foo");
        assert_eq!(impl_type("<Foo as Trait>"), "Foo");
        assert_eq!(impl_type("<a::Foo<T> as Trait>"), "Foo");
        assert_eq!(impl_type("Foo<T>"), "Foo");
    }

    #[test]
    fn idents() {
        assert!(is_ident("abc_1"));
        assert!(is_ident("r#type"));
        assert!(!is_ident("1a"));
        assert!(!is_ident("a-b"));
        assert!(!is_ident(""));
    }
}
