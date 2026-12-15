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

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use atlas_core::refs::module_path_at as span_prefix;
use atlas_core::{ImportForm, Lang, RepoPath, SymbolKind};

use super::crates::{CrateKind, Crates, Extern, join, text};
use crate::core::{FileIdx, FileInput, FileMap, Repo, SymRef};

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
    /// Modules [`Tree::remove_file`] unlinked and left in `modules` (story
    /// #418): no index reaches them, and the Rust state is built again once
    /// they pass [`Tree::too_many_dead`]. Not compared by [`Tree::same`].
    pub dead_modules: usize,
    /// Impl-only types of those modules, left in `impl_types` the same way.
    pub dead_impls: usize,
}

/// What a replay of [`Tree::attach`] saw ([`Tree::patch_file`]).
#[derive(Default)]
pub(crate) struct Replay {
    /// Modules passed through by calls that make modules, in first-pass
    /// order.
    visited: Vec<ModId>,
    seen: HashSet<ModId>,
    /// The impl-only types of the file's modules before the replay.
    old_impl: HashMap<(ModId, String), u32>,
    /// Their indexes in the order the replay met them.
    impl_seen: Vec<u32>,
    /// The replay would have made a module, met another file's module, or
    /// found a new impl-only type.
    failed: bool,
}

impl Replay {
    fn visit(&mut self, m: ModId) {
        if self.seen.insert(m) {
            self.visited.push(m);
        }
    }
}

/// The `mod x;` declarations of a file [`Tree::walk`] follows, with the
/// inline module that holds each.
fn mod_decls(f: &FileInput) -> Vec<(String, String)> {
    f.refs
        .imports
        .iter()
        .filter(|i| i.form == ImportForm::ModDecl && is_ident(&i.module))
        .map(|i| (i.module.clone(), prefix_at(f, i.scope, i.line)))
        .collect()
}

/// The (type, method) key of a method of an `impl` block in the impls
/// index, for a symbol that is one.
fn impl_key(s: &crate::core::SymbolIn) -> Option<(String, String)> {
    if s.kind != SymbolKind::Method || s.parent.is_some() {
        return None;
    }
    let segs = segments(&s.qualified);
    if segs.len() < 2 {
        return None;
    }
    Some((impl_type(segs[segs.len() - 2]).to_owned(), s.name.clone()))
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
            if !t.infers(repo, k) {
                continue;
            }
            let m = t.crate_root[k];
            let pkg = t.crates.crates[k].package;
            let mut cands: Vec<(usize, FileIdx, Vec<String>)> = Vec::new();
            for &i in &t.crates.files[pkg] {
                if !t.file_mods[i as usize].is_empty() {
                    continue;
                }
                if let Some(segs) = t.infer_segs(repo, k, i) {
                    cands.push((segs.len(), i, segs));
                }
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
        for i in 0..repo.files().len() {
            if let Some(m) = self.detach(repo, i as FileIdx) {
                self.walk(repo, m);
            }
        }
    }

    /// [`Tree::detach_rest`] for file `i`, without the walk: its module,
    /// when it is a Rust file of a package with no module yet.
    fn detach(&mut self, repo: &Repo, i: FileIdx) -> Option<ModId> {
        let f = repo.file(i);
        if f.lang != Lang::Rust || !self.file_mods[i as usize].is_empty() {
            return None;
        }
        let p = text(f.path)?;
        // The crate whose root folder holds the file most closely (a
        // test crate for `tests/support/x.rs`), else the package's first.
        let n = self.crates.file_pkg[i as usize]?;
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
            .map(|(k, _)| k)?;
        let dir = match p.strip_suffix("/mod.rs") {
            Some(d) => d.to_owned(),
            None => p.strip_suffix(".rs").unwrap_or(p).to_owned(),
        };
        let m = self.new_module(repo, k, None, Some(i), dir, false);
        self.detached_files += 1;
        Some(m)
    }

    /// Whether crate `k` takes inferred modules: a library, or a binary at
    /// `src/main.rs` of a package without one.
    fn infers(&self, repo: &Repo, k: usize) -> bool {
        let kind = self.crates.crates[k].kind;
        let pkg = self.crates.crates[k].package;
        let has_lib = self
            .crates
            .crates
            .iter()
            .any(|c| c.package == pkg && c.kind == CrateKind::Lib);
        let infer = kind == CrateKind::Lib || (kind == CrateKind::Bin && !has_lib);
        infer && (kind != CrateKind::Bin || self.crates.crates[k].root == self.main_of(repo, pkg))
    }

    /// The module path crate `k` ([`Tree::infers`]) would infer for its
    /// package's file `i` from where it sits under the crate's folder.
    fn infer_segs(&self, repo: &Repo, k: usize, i: FileIdx) -> Option<Vec<String>> {
        let dir = &self.modules[self.crate_root[k] as usize].dir;
        let p = text(repo.file(i).path)?;
        let rel = if dir.is_empty() {
            p
        } else {
            p.strip_prefix(dir.as_str())?.strip_prefix('/')?
        };
        if rel.starts_with("bin/") {
            return None;
        }
        let stem = rel.strip_suffix(".rs")?;
        let mut segs: Vec<String> = stem.split('/').map(str::to_owned).collect();
        if segs.last().is_some_and(|s| s == "mod") {
            segs.pop();
        }
        if segs.is_empty() || segs.iter().any(|s| !is_ident(s)) {
            return None;
        }
        Some(segs)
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
        self.attach_as(repo, m, f, &mut None);
    }

    /// [`Tree::attach`], or with `rp` its replay on a tree where `m` is
    /// already `f`'s module and its inline modules exist (see
    /// [`Tree::patch_file`]): no module is made, and the impl-only types
    /// keep the indexes they had.
    fn attach_as(&mut self, repo: &Repo, m: ModId, f: FileIdx, rp: &mut Option<Replay>) {
        let fi = repo.file(f);
        if rp.is_none() {
            self.modules[m as usize].file = Some(f);
            self.file_mods[f as usize].push(m);
        }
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
            let im = self.inline_as(m, &prefix, krate, &dir, inferred, true, rp);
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
                self.inline_as(m, &prefix, krate, &dir, inferred, true, rp);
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
            let k = match self.modules[im as usize].impl_only.get(ty) {
                Some(&k) => k,
                None => {
                    let k = match rp {
                        None => {
                            self.impl_types.push((f, ty.to_owned(), Vec::new()));
                            (self.impl_types.len() - 1) as u32
                        }
                        // The index the type had: its methods are listed
                        // again.
                        Some(r) => match r.old_impl.get(&(im, ty.to_owned())) {
                            Some(&k) => {
                                r.impl_seen.push(k);
                                self.impl_types[k as usize].2.clear();
                                k
                            }
                            None => {
                                r.failed = true;
                                continue;
                            }
                        },
                    };
                    self.modules[im as usize].impl_only.insert(ty.to_owned(), k);
                    k
                }
            };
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
        self.inline_as(m, prefix, krate, dir, inferred, create, &mut None)
    }

    /// [`Tree::inline`]; in a replay (`rp`), a call that would make a
    /// module, or that meets another file's module where it would make
    /// one, marks the replay failed, and the modules a making call passes
    /// through are recorded.
    #[allow(clippy::too_many_arguments)]
    fn inline_as(
        &mut self,
        m: ModId,
        prefix: &str,
        krate: usize,
        dir: &str,
        inferred: bool,
        create: bool,
        rp: &mut Option<Replay>,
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
                Some(&c) if self.modules[c as usize].file == file => {
                    if create && let Some(r) = rp {
                        r.visit(c);
                    }
                    cur = c;
                }
                Some(_) => {
                    if create && let Some(r) = rp {
                        r.failed = true;
                    }
                    return cur;
                }
                None if create && is_ident(seg) => {
                    if let Some(r) = rp {
                        r.failed = true;
                        return cur;
                    }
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
        for fi in 0..repo.files().len() as FileIdx {
            self.index_file_impls(repo, fi);
        }
    }

    /// [`Tree::index_impls`] for one file. Each list stays in (file,
    /// symbol) order: the file's methods go after those of earlier files.
    fn index_file_impls(&mut self, repo: &Repo, fi: FileIdx) {
        let f = repo.file(fi);
        if f.lang != Lang::Rust {
            return;
        }
        for (si, s) in f.symbols.iter().enumerate() {
            let Some(key) = impl_key(s) else { continue };
            let v = self.impls.entry(key).or_default();
            let r = SymRef {
                file: fi,
                sym: si as u32,
            };
            if !v
                .iter()
                .any(|x| x.file == r.file && repo.symbol(*x).qualified == s.qualified)
            {
                let at = v.partition_point(|x| x.file <= fi);
                v.insert(at, r);
            }
        }
    }

    /// Bring the tree up to date after Rust file `f` changed from its
    /// inputs in `old` to those in `new` (story #416), as [`Tree::build`]
    /// on `new` would leave it, when the file's place in the tree is the
    /// same: the same `mod x;` declarations, held by the same modules, and
    /// the same inline modules, made in the same order. Its modules' items,
    /// `use` leaves, globs and impl-only types are listed again by
    /// replaying [`Tree::attach`] on them. Returns false, with the tree
    /// left part-way, when the place differs: the caller builds it again.
    /// [`Tree::patch_impls`] does the rest.
    pub(crate) fn patch_file(&mut self, old: &Repo, new: &Repo, f: FileIdx) -> bool {
        if mod_decls(old.file(f)) != mod_decls(new.file(f)) {
            return false;
        }
        for m in self.file_mods[f as usize].clone() {
            if !self.reattach(new, m, f) {
                return false;
            }
        }
        true
    }

    /// Replay [`Tree::attach`] of file `f` on its file module `m`.
    fn reattach(&mut self, repo: &Repo, m: ModId, f: FileIdx) -> bool {
        // The file's inline modules under `m`, in the order they were made.
        let mut owned = Vec::new();
        let mut stack = vec![m];
        while let Some(x) = stack.pop() {
            for &c in self.modules[x as usize].children.values() {
                if self.modules[c as usize].file == Some(f) {
                    owned.push(c);
                    stack.push(c);
                }
            }
        }
        owned.sort_unstable();
        owned.dedup();
        let mut r = Replay::default();
        for &x in std::iter::once(&m).chain(&owned) {
            let md = &mut self.modules[x as usize];
            md.items.clear();
            md.uses.clear();
            md.globs.clear();
            for (ty, k) in md.impl_only.drain() {
                r.old_impl.insert((x, ty), k);
            }
        }
        let modules = self.modules.len();
        let mut rp = Some(r);
        self.attach_as(repo, m, f, &mut rp);
        let r = rp.expect("set above");
        let mut impls: Vec<u32> = r.old_impl.values().copied().collect();
        impls.sort_unstable();
        !r.failed && self.modules.len() == modules && r.visited == owned && r.impl_seen == impls
    }

    /// [`Tree::inline`] without making a module: the deepest inline module
    /// of `m`'s file at `prefix`.
    fn find_inline(&self, m: ModId, prefix: &str) -> ModId {
        if prefix.is_empty() {
            return m;
        }
        let file = self.modules[m as usize].file;
        let mut cur = m;
        for seg in prefix.split("::") {
            match self.modules[cur as usize].children.get(seg) {
                Some(&c) if self.modules[c as usize].file == file => cur = c,
                _ => return cur,
            }
        }
        cur
    }

    /// The file of each `mod x;` of module `m` (or of its inline modules)
    /// that [`Tree::walk`] would follow in `repo`: (owner module, name,
    /// the file found, if any), in the file's order.
    fn decl_targets(&self, repo: &Repo, m: ModId) -> Vec<(ModId, String, Option<FileIdx>)> {
        let Some(f) = self.modules[m as usize].file else {
            return Vec::new();
        };
        let fi = repo.file(f);
        let mut out = Vec::new();
        for (name, prefix) in mod_decls(fi) {
            let owner = self.find_inline(m, &prefix);
            if self.modules[owner as usize].file != Some(f) {
                continue;
            }
            let base = join(&self.modules[owner as usize].dir, &name).unwrap_or_default();
            let found = [format!("{base}.rs"), format!("{base}/mod.rs")]
                .into_iter()
                .filter_map(|p| RepoPath::from_bytes(p).ok())
                .find_map(|p| repo.file_index(&p));
            out.push((owner, name, found));
        }
        out
    }

    /// Take Rust file `o` of `old` out of the tree before the file list
    /// changes (story #418), as [`Tree::build`] on `new` (without it)
    /// would leave the rest: when each of its modules is a declared child
    /// or a detached root, not inferred, with no other file's module under
    /// it and no module inferred under the file, and no `x/mod.rs` takes
    /// over the `mod x;` an `x.rs` leaves. The modules are unlinked and
    /// left in the list with no file. False, with the tree left part-way,
    /// otherwise.
    pub(crate) fn remove_file(&mut self, old: &Repo, new: &Repo, o: FileIdx) -> bool {
        if self.path_mods.contains_key(&o) {
            return false;
        }
        let Some(p) = text(old.file(o).path) else {
            return false;
        };
        if let Some(stem) = p.strip_suffix(".rs")
            && !p.ends_with("/mod.rs")
            && p != "mod.rs"
            && RepoPath::from_bytes(format!("{stem}/mod.rs"))
                .is_ok_and(|alt| new.file_index(&alt).is_some())
        {
            return false;
        }
        for m in std::mem::take(&mut self.file_mods[o as usize]) {
            let md = &self.modules[m as usize];
            if md.inferred || self.crate_root.contains(&m) {
                return false;
            }
            // The module and the file's inline modules under it, and nothing
            // else.
            let mut sub = vec![m];
            let mut i = 0;
            while i < sub.len() {
                let x = sub[i];
                for &c in self.modules[x as usize].children.values() {
                    if self.modules[c as usize].file != Some(o) {
                        return false;
                    }
                    sub.push(c);
                }
                if self.modules[x as usize].shadow.is_some() {
                    return false;
                }
                i += 1;
            }
            match self.modules[m as usize].parent {
                Some(pm) => self.modules[pm as usize].children.retain(|_, c| *c != m),
                None => self.detached_files -= 1,
            }
            self.dead_modules += sub.len();
            self.dead_impls += sub
                .iter()
                .map(|&x| self.modules[x as usize].impl_only.len())
                .sum::<usize>();
            for x in sub {
                let md = &mut self.modules[x as usize];
                md.file = None;
                md.parent = None;
                md.children.clear();
                md.items.clear();
                md.uses.clear();
                md.globs.clear();
                md.impl_only.clear();
            }
        }
        true
    }

    /// Whether unlinked modules (or their impl-only types) are a quarter of
    /// their list or more (and over
    /// a few thousand): a long session then builds the Rust state again
    /// rather than let them grow.
    pub(crate) fn too_many_dead(&self) -> bool {
        self.dead_modules * 4 > self.modules.len() + 4_096
            || self.dead_impls * 4 > self.impl_types.len() + 4_096
    }

    /// Move every file index by `map` (story #418): files removed (taken
    /// out by [`Tree::remove_file`] first) leave, files added come in with
    /// no module.
    /// False, with the tree left part-way, when a crate root is gone.
    pub(crate) fn moved(&mut self, new: &Repo, map: &FileMap) -> bool {
        if !self.crates.moved(new, map) {
            return false;
        }
        for md in &mut self.modules {
            md.file = md.file.and_then(|f| map.new_of(f));
        }
        let file_mods = std::mem::take(&mut self.file_mods);
        self.file_mods = map.remap_vec(file_mods, Vec::new);
        for t in &mut self.impl_types {
            t.0 = map.new_of(t.0).unwrap_or(FileIdx::MAX);
        }
        let path_mods = std::mem::take(&mut self.path_mods);
        self.path_mods = path_mods
            .into_iter()
            .filter_map(|(k, v)| {
                let v: Vec<FileIdx> = v.into_iter().filter_map(|f| map.new_of(f)).collect();
                Some((map.new_of(k)?, v))
            })
            .collect();
        self.impls.retain(|_, v| {
            v.retain_mut(|r| match map.new_of(r.file) {
                Some(n) => {
                    r.file = n;
                    true
                }
                None => false,
            });
            !v.is_empty()
        });
        true
    }

    /// [`Tree::patch_file`] after the file list changed (story #418), with
    /// the file's old inputs `old_f` and its new index `f` in `new`; the
    /// tree has been moved ([`Tree::moved`]). Its `mod x;` lines may differ
    /// from before by lines that find no file, that find a file added in
    /// this change (`added`, attached later by [`Tree::add_file`]), or
    /// whose file was removed. False otherwise.
    pub(crate) fn patch_moved(
        &mut self,
        old_f: &FileInput,
        new: &Repo,
        f: FileIdx,
        added: &[FileIdx],
    ) -> bool {
        if mod_decls(old_f) != mod_decls(new.file(f)) {
            let [m] = self.file_mods[f as usize][..] else {
                return false;
            };
            // The `mod` lines as owner and name, before and after; the
            // inline modules are the same or the replay below fails.
            let fi = new.file(f);
            let keyed = |input: &FileInput| -> Vec<(ModId, String)> {
                let mut v: Vec<(ModId, String)> = mod_decls(input)
                    .into_iter()
                    .map(|(name, prefix)| (self.find_inline(m, &prefix), name))
                    .filter(|(o, _)| self.modules[*o as usize].file == Some(f))
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            let (before, after) = (keyed(old_f), keyed(fi));
            let targets = self.decl_targets(new, m);
            for (o, name) in &after {
                if before.contains(&(*o, name.clone()))
                    || self.modules[*o as usize].children.contains_key(name)
                {
                    continue;
                }
                let found = targets
                    .iter()
                    .find(|(x, n, _)| x == o && n == name)
                    .and_then(|t| t.2);
                if found.is_some_and(|t| added.binary_search(&t).is_err()) {
                    return false;
                }
            }
            for (o, name) in &before {
                if after.contains(&(*o, name.clone())) {
                    continue;
                }
                if let Some(&c) = self.modules[*o as usize].children.get(name)
                    && self.modules[c as usize].file != Some(f)
                {
                    return false;
                }
            }
        }
        for m in self.file_mods[f as usize].clone() {
            if !self.reattach(new, m, f) {
                return false;
            }
        }
        true
    }

    /// Put Rust file `f`, added to `new`, in the tree (story #418), as
    /// [`Tree::build`] on `new` would: a child of the one module whose
    /// `mod x;` finds it (not an inferred one), with no child of that name
    /// yet; or, when no module declares it, a module of its own (detached)
    /// when no rule infers it, or none outside a package. Its own `mod`
    /// lines must find no file. False, with the tree left part-way,
    /// otherwise.
    pub(crate) fn add_file(&mut self, new: &Repo, f: FileIdx) -> bool {
        let Some(p) = text(new.file(f).path) else {
            return false;
        };
        let base = p
            .strip_suffix("/mod.rs")
            .or_else(|| p.strip_suffix(".rs"))
            .unwrap_or(p);
        let (pdir, name) = base.rsplit_once('/').unwrap_or(("", base));
        let mut owners: Vec<(ModId, String)> = Vec::new();
        if is_ident(name) && base != p {
            // A `mod x;` finds `<owner folder>/x.rs` or `x/mod.rs`: only
            // modules with that folder can own it.
            let at: Vec<ModId> = (0..self.modules.len() as ModId)
                .filter(|&m| {
                    let md = &self.modules[m as usize];
                    md.file.is_some() && md.dir == pdir
                })
                .collect();
            let mut files: Vec<FileIdx> = at
                .iter()
                .filter_map(|&m| self.modules[m as usize].file)
                .collect();
            files.sort_unstable();
            files.dedup();
            for g in files {
                for fm in self.file_mods[g as usize].clone() {
                    for (o, n, found) in self.decl_targets(new, fm) {
                        if found == Some(f) && n == name && at.contains(&o) {
                            owners.push((o, n));
                        }
                    }
                }
            }
        }
        owners.sort();
        owners.dedup();
        let m = match owners[..] {
            [] => {
                if self.crates.file_pkg[f as usize].is_none() {
                    return true;
                }
                let pkg = self.crates.file_pkg[f as usize];
                let inferable = (0..self.crates.crates.len()).any(|k| {
                    Some(self.crates.crates[k].package) == pkg
                        && self.infers(new, k)
                        && self.infer_segs(new, k, f).is_some()
                });
                if inferable {
                    return false;
                }
                match self.detach(new, f) {
                    Some(m) => m,
                    None => return false,
                }
            }
            [(o, ref n)] => {
                let od = &self.modules[o as usize];
                if od.inferred || od.children.contains_key(n) {
                    return false;
                }
                // In a detached tree, a rule that infers the file comes
                // first.
                let mut root = o;
                while let Some(up) = self.modules[root as usize].parent {
                    root = up;
                }
                if !self.crate_root.contains(&root) {
                    let k = self.modules[o as usize].krate;
                    let pkg = self.crates.crates[k].package;
                    if self.crates.file_pkg[f as usize] == Some(pkg)
                        && (0..self.crates.crates.len()).any(|k| {
                            self.crates.crates[k].package == pkg
                                && self.infers(new, k)
                                && self.infer_segs(new, k, f).is_some()
                        })
                    {
                        return false;
                    }
                }
                let krate = self.modules[o as usize].krate;
                let d = join(&self.modules[o as usize].dir, n).unwrap_or_default();
                let c = self.new_module(new, krate, Some(o), Some(f), d, false);
                self.modules[o as usize].children.insert(n.clone(), c);
                c
            }
            _ => return false,
        };
        // Its own `mod` lines find nothing, so the walk would add nothing.
        self.decl_targets(new, m).iter().all(|(o, n, found)| {
            found.is_none() || self.modules[*o as usize].children.contains_key(n)
        })
    }

    /// The impls index after the Rust files `files` changed from their
    /// inputs in `old` to those in `new`, as [`Tree::index_impls`] on `new`
    /// would leave it.
    pub(crate) fn patch_impls(&mut self, old: &Repo, new: &Repo, files: &[FileIdx]) {
        for &fi in files {
            for s in old.file(fi).symbols {
                let Some(key) = impl_key(s) else { continue };
                if let Some(v) = self.impls.get_mut(&key) {
                    v.retain(|x| x.file != fi);
                    if v.is_empty() {
                        self.impls.remove(&key);
                    }
                }
            }
        }
        for &fi in files {
            self.index_file_impls(new, fi);
        }
    }

    /// [`Tree::patch_impls`] after the file list changed (story #418), the
    /// tree moved: `changed` are new indexes of files in both, with their
    /// old inputs in `old` at `map`'s old indexes; `map`'s added files come
    /// in. Removed files left in [`Tree::moved`].
    pub(crate) fn patch_impls_moved(
        &mut self,
        old: &Repo,
        new: &Repo,
        map: &FileMap,
        changed: &[FileIdx],
    ) {
        for &fi in changed {
            let Some(o) = map.old_of(fi) else { continue };
            for s in old.file(o).symbols {
                let Some(key) = impl_key(s) else { continue };
                if let Some(v) = self.impls.get_mut(&key) {
                    v.retain(|x| x.file != fi);
                    if v.is_empty() {
                        self.impls.remove(&key);
                    }
                }
            }
        }
        for fi in changed.iter().copied().chain(map.added()) {
            self.index_file_impls(new, fi);
        }
    }

    /// Whether `other` holds the same tree up to module numbering: a patch
    /// across a change of the file list (story #418) appends the modules it
    /// makes and leaves those it takes out unlinked, so the numbers differ
    /// from a fresh build while every lookup gives the same answer. Modules
    /// are matched from the crate roots and each file's modules along
    /// parents, children and shadows, one to one; matched modules must
    /// agree in everything else, impl-only types compared by content.
    pub(crate) fn same(&self, other: &Tree) -> bool {
        if self.crates != other.crates
            || self.crate_root.len() != other.crate_root.len()
            || self.file_mods.len() != other.file_mods.len()
            || self.impls != other.impls
            || self.inferred_files != other.inferred_files
            || self.detached_files != other.detached_files
            || self.path_mods != other.path_mods
        {
            return false;
        }
        let mut fwd: HashMap<ModId, ModId> = HashMap::new();
        let mut back: HashMap<ModId, ModId> = HashMap::new();
        let mut queue: Vec<(ModId, ModId)> = Vec::new();
        let mut pair = |a: ModId, b: ModId, q: &mut Vec<(ModId, ModId)>| -> bool {
            match fwd.get(&a) {
                Some(&x) => x == b,
                None => {
                    if back.insert(b, a).is_some() {
                        return false;
                    }
                    fwd.insert(a, b);
                    q.push((a, b));
                    true
                }
            }
        };
        for (&a, &b) in self.crate_root.iter().zip(&other.crate_root) {
            if !pair(a, b, &mut queue) {
                return false;
            }
        }
        for (va, vb) in self.file_mods.iter().zip(&other.file_mods) {
            if va.len() != vb.len() {
                return false;
            }
            for (&a, &b) in va.iter().zip(vb) {
                if !pair(a, b, &mut queue) {
                    return false;
                }
            }
        }
        while let Some((a, b)) = queue.pop() {
            let (x, y) = (&self.modules[a as usize], &other.modules[b as usize]);
            if x.krate != y.krate
                || x.file != y.file
                || x.dir != y.dir
                || x.items != y.items
                || x.uses != y.uses
                || x.globs != y.globs
                || x.inferred != y.inferred
                || x.children.len() != y.children.len()
                || x.impl_only.len() != y.impl_only.len()
            {
                return false;
            }
            let linked = match (x.parent, y.parent) {
                (None, None) => true,
                (Some(p), Some(q)) => pair(p, q, &mut queue),
                _ => false,
            } && match (x.shadow, y.shadow) {
                (None, None) => true,
                (Some(p), Some(q)) => pair(p, q, &mut queue),
                _ => false,
            };
            if !linked {
                return false;
            }
            for (name, &c) in &x.children {
                match y.children.get(name) {
                    Some(&d) if pair(c, d, &mut queue) => {}
                    _ => return false,
                }
            }
            for (ty, &k) in &x.impl_only {
                let same = y.impl_only.get(ty).is_some_and(|&l| {
                    self.impl_types.get(k as usize) == other.impl_types.get(l as usize)
                });
                if !same {
                    return false;
                }
            }
        }
        true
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

    /// The crates file `f` is in, each through a chain of modules up to
    /// the crate's root. Empty when that is not known: a file in no tree,
    /// or in a detached module (its crate is a guess).
    fn crates_of(&self, f: FileIdx) -> Vec<usize> {
        let mut out = Vec::new();
        for &m in self.file_mods.get(f as usize).into_iter().flatten() {
            let mut top = m;
            // Bounded: guards against parent cycles.
            for _ in 0..self.modules.len() {
                match self.modules[top as usize].parent {
                    Some(p) => top = p,
                    None => break,
                }
            }
            let k = self.modules[m as usize].krate;
            if self.crate_root.get(k) != Some(&top) {
                return Vec::new();
            }
            if !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }

    /// Whether code in file `f` can see the items of file `d` of the same
    /// unit by name alone (bug #496): when, in each of `f`'s crates, they
    /// share the crate or `d` is in the library of that crate's package and
    /// the crate is not the library or the build script (binaries, tests,
    /// examples and benches depend on their package's library). A file
    /// several crates declare as a module (tokio's `tests/support` files)
    /// sees only what all of them give it (bug #537). True when either
    /// file's crates are not known.
    pub(crate) fn sees(&self, f: FileIdx, d: FileIdx) -> bool {
        let (fs, ds) = (self.crates_of(f), self.crates_of(d));
        if fs.is_empty() || ds.is_empty() {
            return true;
        }
        let cs = &self.crates.crates;
        fs.iter().all(|&a| {
            ds.iter().any(|&b| {
                a == b
                    || (cs[b].kind == CrateKind::Lib
                        && cs[a].package == cs[b].package
                        && !matches!(cs[a].kind, CrateKind::Lib | CrateKind::Build))
            })
        })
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
        let md = &self.modules[m as usize];
        let mut out = Vec::new();
        if let (Some(f), Some(items)) = (md.file, md.items.get(name)) {
            out.extend(items.iter().map(|&s| Def::Sym(SymRef { file: f, sym: s })));
        }
        if let Some(&c) = md.children.get(name) {
            out.push(Def::Mod(c));
        }
        // Re-entered for the same name (a `use` leaf whose path passes
        // through it, `mod parse; use crate::here::parse::parse;`, bug
        // #548): the items and child modules answer without recursion; only
        // the `use` leaves and globs could loop.
        if stack.len() >= MAX_DEPTH || stack.iter().any(|(x, n)| *x == m && n == name) {
            return dedup(out);
        }
        stack.push((m, name.to_owned()));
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
    fn dead_modules_past_a_quarter_rebuild() {
        let mut t = Tree::default();
        t.modules = vec![
            t.modules.first().cloned().unwrap_or(Module {
                krate: 0,
                parent: None,
                file: None,
                dir: String::new(),
                children: Default::default(),
                items: Default::default(),
                uses: Vec::new(),
                globs: Vec::new(),
                impl_only: Default::default(),
                shadow: None,
                inferred: false,
            });
            20_000
        ];
        t.dead_modules = 6_000;
        assert!(!t.too_many_dead());
        t.dead_modules = 6_025;
        assert!(t.too_many_dead());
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
