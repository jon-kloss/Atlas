//! The Python resolver (SDD 18.3 step 2: "Python packages and relative
//! imports").
//!
//! - **Source roots** ([`index`]): the repository root; each unit's folder
//!   (`pyproject.toml`, `setup.py`) and its `src`; folders a `pyproject.toml`
//!   text names (`package-dir`, `packages.find.where`, poetry `from`); and
//!   the parent of every top-level package (a folder with `__init__.py`
//!   whose parent has none). `setup.py` and `setup.cfg` are never read.
//! - A dotted name is a package (`a/b/__init__.py`), a module (`a/b.py`) or
//!   a namespace folder (Python files, no `__init__.py`), under each root.
//!   A match under the importing file's own (deepest) root wins, else the
//!   shortest root path. More than one distinct match is Likely for the
//!   `Imports` edge, and references through such an import are left to the
//!   core's fallbacks. `.py` is preferred to `.pyi`.
//! - A relative import starts at the importing file's folder and goes up
//!   `level - 1` folders; it does not use roots.
//! - `from m import n`: `n` is followed through `m`: a submodule of the
//!   package `m`, else a top-level symbol, else a name `m` imports (`from`,
//!   `import`, or a star import of another module), with a depth limit of
//!   20 and cycle detection. The `Imports` edge goes to the defining file,
//!   and a second edge to `m` itself when that is another file (the
//!   statement runs `m`: `from pkg import f` imports `pkg/__init__.py` and
//!   the file defining `f`). A name `m` defines that is not a
//!   symbol (a lower-case variable) gives an edge to `m`, and so does a
//!   name that leads out of the repository through `m` (`m` imports it from
//!   an installed package).
//! - `from m import *`: an edge to `m`. Names reach a file through it when
//!   `m`'s `exported` flag is set: a literal `__all__` list is honoured by
//!   the parser's flag, with no literal every name not starting with `_` is
//!   public. Names `m` imports count as public unless they start with `_`.
//! - `import a.b.c` binds `a`; `import a.b as x` binds `x` to `a.b`. A
//!   qualifier (`a.b.c.f()`) is walked through packages, then the name is
//!   looked up in the module. `Class.method()` resolves to the member
//!   `Class.method`.
//! - Calls on values (`self.x()`, `x.f()`, `self.cache.get()`,
//!   `super().f()`, `a.b().c()`) go first through the receiver step
//!   ([`types`], story #405): the receiver's written type, then the method
//!   in the class's method resolution order. When it gives up, `self.x()`
//!   and `cls.x()` resolve to a member of the nearest enclosing class of
//!   the same file, and other calls go on to the core's fallbacks.
//!   For a qualified call, a unique method reached only through unit
//!   membership is Possible if its name also belongs to a common builtin
//!   type: `x.extend()` may be a list operation (issue #585).
//!   A function or class defined inside a function or method is never a
//!   target of those fallbacks, from a file of any language (issue #461):
//!   only the same-file step reaches it.
//! - An import inside a function binds only in that function and its
//!   nested definitions. `if TYPE_CHECKING:` and `try/except ImportError`
//!   imports bind like any other; with the same name bound twice the first
//!   that resolves wins.
//! - Imports and names that lead out of the repository (standard library,
//!   installed packages) give no edge and are counted outside. Two
//!   conditional definitions of one name are one target (the first by
//!   ordinal).
//! - Not handled: `sys.path` changes, `importlib`, `__import__`, module
//!   `__getattr__`, `__all__` built dynamically, string references.

mod index;
mod types;

use crate::core::{LangState, Owned};
use std::collections::HashMap;
use std::sync::Arc;

use atlas_core::{Confidence, Import, ImportForm, Lang, RefKind, Reference, SymbolKind};

use super::Manifests;
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, FileMap, LangResolver, Prepared, Repo, Resolution,
    SymRef, Target,
};
use index::{Index, M, ModRes};
use types::Types;

/// The Python resolver. Holds the manifest texts of the run.
pub struct PythonResolver {
    manifests: Arc<Manifests>,
}

impl PythonResolver {
    pub fn new(manifests: Arc<Manifests>) -> Self {
        PythonResolver { manifests }
    }
}

impl LangResolver for PythonResolver {
    fn lang(&self) -> &[Lang] {
        &[Lang::Python]
    }

    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a> {
        Box::new(Owned::new(
            Box::new(PyState::new(repo, &self.manifests)),
            repo,
        ))
    }

    fn state(&self, repo: &Repo) -> Option<Box<dyn LangState>> {
        Some(Box::new(PyState::new(repo, &self.manifests)))
    }
}

/// What the Python resolver found in a repository, for reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PythonSurvey {
    pub python_files: usize,
    /// Folders with an `__init__.py` or `__init__.pyi`.
    pub packages: usize,
    /// Source roots, shortest first.
    pub roots: Vec<String>,
}

/// Survey the source roots and packages of `repo`.
pub fn survey(repo: &Repo, manifests: &Manifests) -> PythonSurvey {
    let ix = Index::build(repo, manifests);
    PythonSurvey {
        python_files: ix.python_files,
        packages: ix.packages(),
        roots: ix.roots.clone(),
    }
}

/// What a name leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Def {
    Sym(SymRef),
    /// A module file or package.
    Mod(FileIdx),
    /// A namespace folder.
    Ns(String),
    /// Outside the repository.
    Outside,
    /// The module is known and has no definition of the name (a variable).
    Missing(FileIdx),
    /// Not followed: unknown module, cycle, depth, ambiguity.
    Unresolved,
}

impl Def {
    fn from_m(m: M) -> Def {
        match m {
            M::File(f) => Def::Mod(f),
            M::Ns(d) => Def::Ns(d),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BindKind {
    /// `from m import names[i]`.
    Name(u32),
    /// `import a.b` binds `a` (`upto` 1); `import a.b as x` binds `a.b`
    /// (`upto` 0 is the whole module).
    Mod { upto: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bind {
    /// Enclosing symbol of the import; `None` at module level.
    scope: Option<u32>,
    imp: u32,
    kind: BindKind,
}

#[derive(Debug, Default, PartialEq)]
struct PyFile {
    /// Top-level symbols by name, the first by index.
    top: HashMap<String, u32>,
    by_qual: HashMap<String, u32>,
    binds: HashMap<String, Vec<Bind>>,
    /// Indexes of star imports.
    globs: Vec<u32>,
}

/// The Python resolver's state for one run: owned, so it is kept between
/// edits (story #416).
#[derive(Debug, PartialEq)]
struct PyState {
    ix: Index,
    /// Boxed: most files of a mixed repository are not Python, and the list
    /// moves whole when files come or go (story #418).
    files: Vec<Option<Box<PyFile>>>,
    types: Types,
}

/// [`PyState`] bound to the repository it answers for.
struct PyPrepared<'a> {
    repo: &'a Repo<'a>,
    st: &'a PyState,
}

impl std::ops::Deref for PyPrepared<'_> {
    type Target = PyState;

    fn deref(&self) -> &PyState {
        self.st
    }
}

/// A stack of (file, name) lookups under way, for cycles and depth.
type Stack = Vec<(FileIdx, String)>;
const MAX_DEPTH: usize = 20;

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && c.all(|c| c == '_' || c.is_alphanumeric())
}

fn segments(module: &str) -> Vec<&str> {
    if module.is_empty() {
        Vec::new()
    } else {
        module.split('.').collect()
    }
}

/// Whether symbol kind `k` can be the target of reference kind `r`.
fn fits(r: RefKind, k: SymbolKind) -> bool {
    use SymbolKind as S;
    match r {
        RefKind::Call => matches!(k, S::Function | S::Method | S::Class),
        RefKind::TypeUse => matches!(k, S::Class | S::Type | S::Enum | S::Interface | S::Trait),
        RefKind::Inherit => matches!(k, S::Class | S::Interface | S::Trait),
    }
}

/// Public methods of Python's list, dict, set and str. A collision weakens
/// a name-only guess, but does not establish that the receiver is a builtin.
/// See https://docs.python.org/3/library/stdtypes.html.
fn is_builtin_method(name: &str) -> bool {
    matches!(
        name,
        "append"
            | "clear"
            | "copy"
            | "count"
            | "extend"
            | "index"
            | "insert"
            | "pop"
            | "remove"
            | "reverse"
            | "sort"
            | "fromkeys"
            | "get"
            | "items"
            | "keys"
            | "popitem"
            | "setdefault"
            | "update"
            | "values"
            | "add"
            | "difference"
            | "difference_update"
            | "discard"
            | "intersection"
            | "intersection_update"
            | "isdisjoint"
            | "issubset"
            | "issuperset"
            | "symmetric_difference"
            | "symmetric_difference_update"
            | "union"
            | "capitalize"
            | "casefold"
            | "center"
            | "encode"
            | "endswith"
            | "expandtabs"
            | "find"
            | "format"
            | "format_map"
            | "isalnum"
            | "isalpha"
            | "isascii"
            | "isdecimal"
            | "isdigit"
            | "isidentifier"
            | "islower"
            | "isnumeric"
            | "isprintable"
            | "isspace"
            | "istitle"
            | "isupper"
            | "join"
            | "ljust"
            | "lower"
            | "lstrip"
            | "maketrans"
            | "partition"
            | "removeprefix"
            | "removesuffix"
            | "replace"
            | "rfind"
            | "rindex"
            | "rjust"
            | "rpartition"
            | "rsplit"
            | "rstrip"
            | "split"
            | "splitlines"
            | "startswith"
            | "strip"
            | "swapcase"
            | "title"
            | "translate"
            | "upper"
            | "zfill"
    )
}

/// Built-in names and exceptions: outside when nothing in scope defines them.
fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "print"
            | "len"
            | "range"
            | "isinstance"
            | "issubclass"
            | "int"
            | "str"
            | "float"
            | "bool"
            | "bytes"
            | "bytearray"
            | "list"
            | "dict"
            | "set"
            | "frozenset"
            | "tuple"
            | "object"
            | "type"
            | "super"
            | "open"
            | "sorted"
            | "reversed"
            | "enumerate"
            | "zip"
            | "map"
            | "filter"
            | "any"
            | "all"
            | "min"
            | "max"
            | "sum"
            | "abs"
            | "round"
            | "repr"
            | "hash"
            | "id"
            | "iter"
            | "next"
            | "getattr"
            | "setattr"
            | "hasattr"
            | "delattr"
            | "callable"
            | "property"
            | "staticmethod"
            | "classmethod"
            | "format"
            | "vars"
            | "dir"
            | "input"
            | "ord"
            | "chr"
            | "hex"
            | "bin"
            | "oct"
            | "divmod"
            | "pow"
            | "slice"
            | "memoryview"
            | "complex"
            | "Exception"
            | "BaseException"
            | "ValueError"
            | "TypeError"
            | "KeyError"
            | "IndexError"
            | "AttributeError"
            | "RuntimeError"
            | "NotImplementedError"
            | "ImportError"
            | "OSError"
            | "IOError"
            | "StopIteration"
            | "AssertionError"
            | "LookupError"
            | "ArithmeticError"
            | "ZeroDivisionError"
            | "FileNotFoundError"
            | "PermissionError"
            | "UnicodeError"
            | "UnicodeDecodeError"
            | "Warning"
            | "DeprecationWarning"
            | "UserWarning"
            | "RuntimeWarning"
            | "NotImplemented"
            | "Ellipsis"
            | "globals"
            | "locals"
            | "exec"
            | "eval"
            | "compile"
            | "isinstance_"
    )
}

impl PyState {
    fn new(repo: &Repo, manifests: &Manifests) -> Self {
        let ix = Index::build(repo, manifests);
        let files = repo
            .files()
            .iter()
            .map(|f| (f.lang == Lang::Python).then(|| Box::new(PyPrepared::file_tables(f))))
            .collect();
        let mut st = PyState {
            ix,
            files,
            types: Types::default(),
        };
        st.types = PyPrepared { repo, st: &st }.build_types();
        st
    }
}

impl LangState for PyState {
    fn resolve_imports(&self, repo: &Repo, file: &FileInput, out: &mut Bindings) {
        PyPrepared { repo, st: self }.resolve_imports(file, out);
    }

    fn resolve_ref(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        bindings: &Bindings,
    ) -> Resolution {
        PyPrepared { repo, st: self }.resolve_ref(file, r, bindings)
    }

    fn value_receiver(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        PyPrepared { repo, st: self }.value_receiver(file, r)
    }

    fn weak_unit_match(&self, repo: &Repo, r: &Reference, target: SymRef) -> bool {
        r.kind == RefKind::Call
            && !r.qualifier.is_empty()
            && repo.file(target.file).lang == Lang::Python
            && repo.symbol(target).kind == SymbolKind::Method
            && is_builtin_method(&r.name)
    }

    fn fallback_target(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        target: SymRef,
    ) -> bool {
        PyPrepared { repo, st: self }.fallback_target(file, r, target)
    }

    /// Only Python files: the module index comes from paths and manifests,
    /// the tables and types from Python files.
    fn reads(&self, lang: Lang) -> bool {
        lang == Lang::Python
    }

    /// Each changed file's tables again; the module index (paths and
    /// manifests) is kept; the types, which follow bases and imports across
    /// files, are built again.
    fn update(&mut self, old: &Repo, new: &Repo, changed: &[FileIdx]) -> bool {
        for &fi in changed {
            let f = new.file(fi);
            if (f.lang == Lang::Python) != (old.file(fi).lang == Lang::Python) {
                return false;
            }
            if f.lang == Lang::Python {
                self.files[fi as usize] = Some(Box::new(PyPrepared::file_tables(f)));
            }
        }
        // As in `new`: built with no types.
        self.types = Types::default();
        self.types = PyPrepared {
            repo: new,
            st: self,
        }
        .build_types();
        true
    }

    /// The module index moved or built again from the paths
    /// ([`Index::moved`]), each file's tables moved, the added and changed
    /// files' tables made again, the types built again.
    fn update_files(&mut self, old: &Repo, new: &Repo, map: &FileMap, changed: &[FileIdx]) -> bool {
        let ix = std::mem::replace(&mut self.ix, Index::empty());
        self.ix = ix.moved(old, new, map);
        let files = std::mem::take(&mut self.files);
        self.files = map.remap_vec(files, || None);
        for fi in map.added() {
            let f = new.file(fi);
            self.files[fi as usize] =
                (f.lang == Lang::Python).then(|| Box::new(PyPrepared::file_tables(f)));
        }
        for &fi in changed {
            let f = new.file(fi);
            let Some(o) = map.old_of(fi) else { continue };
            if (f.lang == Lang::Python) != (old.file(o).lang == Lang::Python) {
                return false;
            }
            if f.lang == Lang::Python {
                self.files[fi as usize] = Some(Box::new(PyPrepared::file_tables(f)));
            }
        }
        self.types = Types::default();
        self.types = PyPrepared {
            repo: new,
            st: self,
        }
        .build_types();
        true
    }

    fn same(&self, other: &dyn LangState) -> bool {
        other.as_any().downcast_ref::<PyState>() == Some(self)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl<'a> PyPrepared<'a> {
    fn file_tables(f: &FileInput) -> PyFile {
        let mut t = PyFile::default();
        for (i, s) in f.symbols.iter().enumerate() {
            t.by_qual.entry(s.qualified.clone()).or_insert(i as u32);
            if s.parent.is_none_or(|p| p as usize >= f.symbols.len()) {
                t.top.entry(s.name.clone()).or_insert(i as u32);
            }
        }
        for (ii, imp) in f.refs.imports.iter().enumerate() {
            let scope = imp.scope.filter(|&s| (s as usize) < f.symbols.len());
            let ii = ii as u32;
            match imp.form {
                ImportForm::Named => {
                    for (ni, n) in imp.names.iter().enumerate() {
                        let local = n.alias.as_deref().unwrap_or(&n.name);
                        t.binds.entry(local.to_owned()).or_default().push(Bind {
                            scope,
                            imp: ii,
                            kind: BindKind::Name(ni as u32),
                        });
                    }
                }
                ImportForm::Namespace => {
                    let alias = imp.names.first().and_then(|n| n.alias.as_deref());
                    let (local, upto) = match alias {
                        Some(a) => (a, 0),
                        None => (imp.module.split('.').next().unwrap_or(""), 1),
                    };
                    if !local.is_empty() {
                        t.binds.entry(local.to_owned()).or_default().push(Bind {
                            scope,
                            imp: ii,
                            kind: BindKind::Mod { upto },
                        });
                    }
                }
                ImportForm::Glob if scope.is_none() => t.globs.push(ii),
                _ => {}
            }
        }
        t
    }

    fn idx(&self, f: &FileInput) -> Option<FileIdx> {
        self.repo.file_index(f.path)
    }

    fn pf(&self, f: FileIdx) -> Option<&'a PyFile> {
        self.st.files[f as usize].as_deref()
    }

    fn module_of(&self, f: FileIdx, imp: &Import) -> ModRes {
        let segs = segments(&imp.module);
        if imp.level > 0 {
            self.ix.relative(f, imp.level, &segs)
        } else {
            self.ix.absolute(f, &segs)
        }
    }

    /// `name` in module `m`.
    fn member(&self, m: &M, name: &str, st: &mut Stack) -> Def {
        match m {
            M::File(g) => self.def_in(*g, name, true, false, st),
            M::Ns(d) => self.ix.child(d, name).map_or(Def::Unresolved, Def::from_m),
        }
    }

    /// What one import binding leads to.
    fn eval(&self, f: FileIdx, b: &Bind, st: &mut Stack) -> Def {
        let imp = &self.repo.file(f).refs.imports[b.imp as usize];
        let mr = match b.kind {
            BindKind::Name(_) => self.module_of(f, imp),
            BindKind::Mod { upto } => {
                let mut segs = segments(&imp.module);
                if upto > 0 {
                    segs.truncate(upto as usize);
                }
                self.ix.absolute(f, &segs)
            }
        };
        let Some(t) = mr.target else {
            return if mr.outside {
                Def::Outside
            } else {
                Def::Unresolved
            };
        };
        if mr.likely {
            return Def::Unresolved;
        }
        match b.kind {
            BindKind::Name(ni) => self.member(&t, &imp.names[ni as usize].name, st),
            BindKind::Mod { .. } => Def::from_m(t),
        }
    }

    /// `name` among the module-level definitions and imports of file `f`.
    /// `sub`: a package's submodules count. `star`: reached through a star
    /// import, so only public names.
    fn def_in(&self, f: FileIdx, name: &str, sub: bool, star: bool, st: &mut Stack) -> Def {
        if st.len() >= MAX_DEPTH || st.iter().any(|(g, n)| *g == f && n == name) {
            return Def::Unresolved;
        }
        st.push((f, name.to_owned()));
        let d = self.def_in_inner(f, name, sub, star, st);
        st.pop();
        d
    }

    fn def_in_inner(&self, f: FileIdx, name: &str, sub: bool, star: bool, st: &mut Stack) -> Def {
        let Some(pf) = self.pf(f) else {
            return Def::Unresolved;
        };
        if sub
            && self.ix.is_pkg(f)
            && let Some(m) = self.ix.child(self.ix.dir_of(f), name)
        {
            return Def::from_m(m);
        }
        if let Some(&i) = pf.top.get(name) {
            let s = SymRef { file: f, sym: i };
            if !star || self.repo.symbol(s).exported {
                return Def::Sym(s);
            }
            return Def::Missing(f);
        }
        if let Some(bs) = pf.binds.get(name) {
            for b in bs.iter().filter(|b| b.scope.is_none()) {
                let d = self.eval(f, b, st);
                if d != Def::Unresolved {
                    return d;
                }
            }
        }
        let imports = &self.repo.file(f).refs.imports;
        for &gi in &pf.globs {
            if name.starts_with('_') {
                break;
            }
            if let Some(M::File(g)) = self.module_of(f, &imports[gi as usize]).target
                && g != f
            {
                let d = self.def_in(g, name, false, true, st);
                if matches!(d, Def::Sym(_) | Def::Mod(_) | Def::Ns(_) | Def::Outside) {
                    return d;
                }
            }
        }
        Def::Missing(f)
    }

    /// Whether symbol `anc` is `s` or one of its enclosing symbols.
    fn encloses(f: &FileInput, anc: u32, s: Option<u32>) -> bool {
        let mut cur = s;
        let mut hops = 0;
        while let Some(c) = cur {
            if c == anc {
                return true;
            }
            cur = f.symbols.get(c as usize).and_then(|x| x.parent);
            hops += 1;
            if hops > 64 {
                break;
            }
        }
        false
    }

    /// What a bare name means in `file` at `scope`: a function-local
    /// import, a top-level definition, a module-level import or star
    /// import, a built-in.
    fn name_def(&self, i: FileIdx, name: &str, scope: Option<u32>, st: &mut Stack) -> Def {
        let file = self.repo.file(i);
        let Some(pf) = self.pf(i) else {
            return Def::Unresolved;
        };
        if let Some(bs) = pf.binds.get(name) {
            for b in bs {
                // A class body's names are not visible inside its methods.
                if let Some(s) = b.scope
                    && Self::encloses(file, s, scope)
                    && (Some(s) == scope || file.symbols[s as usize].kind != SymbolKind::Class)
                {
                    let d = self.eval(i, b, st);
                    if d != Def::Unresolved {
                        return d;
                    }
                }
            }
        }
        match self.def_in(i, name, false, false, st) {
            Def::Missing(_) if is_builtin(name) => Def::Outside,
            d => d,
        }
    }

    /// The member `name` of class symbol `c`.
    fn class_member(&self, c: SymRef, name: &str) -> Option<SymRef> {
        let pf = self.pf(c.file)?;
        let q = format!("{}.{name}", self.repo.symbol(c).qualified);
        pf.by_qual.get(q.as_str()).map(|&i| SymRef {
            file: c.file,
            sym: i,
        })
    }

    /// The nearest class symbol enclosing `scope` (for `self` and `cls`).
    fn enclosing_class(f: &FileInput, scope: Option<u32>) -> Option<u32> {
        let mut cur = scope.filter(|&s| (s as usize) < f.symbols.len());
        let mut hops = 0;
        while let Some(c) = cur {
            let s = &f.symbols[c as usize];
            if s.kind == SymbolKind::Class {
                return Some(c);
            }
            cur = s.parent.filter(|&p| (p as usize) < f.symbols.len());
            hops += 1;
            if hops > 64 {
                break;
            }
        }
        None
    }

    fn answer(&self, k: RefKind, d: Def) -> Resolution {
        match d {
            Def::Sym(s) if fits(k, self.repo.symbol(s).kind) => Resolution::One(Target::Symbol(s)),
            Def::Outside => Resolution::Outside,
            _ => Resolution::None,
        }
    }

    /// `Imports` edges and the binding for the result of one imported name.
    fn edges(&self, d: &Def, line: u32, out: &mut Bindings) {
        let file = match d {
            Def::Sym(s) => Some(s.file),
            Def::Mod(g) | Def::Missing(g) => Some(*g),
            _ => None,
        };
        match (file, d) {
            (Some(g), _) => out.import_file(g, line),
            (None, Def::Outside) => out.import_outside(),
            _ => out.import_unresolved(),
        }
    }
}

/// The file a name's definition is in, if any.
fn def_file(d: &Def) -> Option<FileIdx> {
    match d {
        Def::Sym(s) => Some(s.file),
        Def::Mod(g) | Def::Missing(g) => Some(*g),
        _ => None,
    }
}

fn binding(d: &Def) -> Binding {
    match d {
        Def::Sym(s) => Binding::Symbol(*s),
        Def::Mod(g) => Binding::File(*g),
        _ => Binding::Unknown,
    }
}

impl Prepared for PyPrepared<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        let Some(i) = self.idx(file) else { return };
        let mut st = Stack::new();
        for imp in &file.refs.imports {
            let mr = self.module_of(i, imp);
            let conf = if mr.likely {
                Confidence::Likely
            } else {
                Confidence::Resolved
            };
            let Some(target) = mr.target.clone() else {
                let locals: Vec<&str> = match imp.form {
                    ImportForm::Named => imp
                        .names
                        .iter()
                        .map(|n| n.alias.as_deref().unwrap_or(&n.name))
                        .collect(),
                    ImportForm::Namespace => vec![
                        imp.names
                            .first()
                            .and_then(|n| n.alias.as_deref())
                            .unwrap_or_else(|| imp.module.split('.').next().unwrap_or("")),
                    ],
                    _ => Vec::new(),
                };
                for l in &locals {
                    out.bind(l, Binding::Unknown);
                }
                for _ in 0..locals.len().max(1) {
                    if mr.outside {
                        out.import_outside();
                    } else {
                        out.import_unresolved();
                    }
                }
                continue;
            };
            match imp.form {
                ImportForm::Namespace => {
                    let alias = imp.names.first().and_then(|n| n.alias.as_deref());
                    let local =
                        alias.map_or_else(|| imp.module.split('.').next().unwrap_or(""), |a| a);
                    let bound = if alias.is_some() {
                        Def::from_m(target.clone())
                    } else {
                        let segs = segments(&imp.module);
                        match self.ix.absolute(i, &segs[..1]).target {
                            Some(t) => Def::from_m(t),
                            None => Def::Unresolved,
                        }
                    };
                    out.bind(
                        local,
                        if mr.likely {
                            Binding::Unknown
                        } else {
                            binding(&bound)
                        },
                    );
                    match target {
                        M::File(g) => out.import_file_as(g, imp.line, conf),
                        M::Ns(_) => out.import_unresolved(),
                    }
                }
                ImportForm::Named => {
                    for n in &imp.names {
                        let local = n.alias.as_deref().unwrap_or(&n.name);
                        if mr.likely {
                            out.bind(local, Binding::Unknown);
                            match &target {
                                M::File(g) => out.import_file_as(*g, imp.line, conf),
                                M::Ns(_) => out.import_unresolved(),
                            }
                            continue;
                        }
                        let d = self.member(&target, &n.name, &mut st);
                        out.bind(local, binding(&d));
                        match (&d, &target) {
                            // A name that leads out of the repository
                            // through a module of it: the file still
                            // depends on that module.
                            (Def::Outside, M::File(g)) => out.import_file_as(*g, imp.line, conf),
                            _ => {
                                self.edges(&d, imp.line, out);
                                // The statement also imports the module it
                                // names (`from django.urls import include`
                                // runs `django/urls/__init__.py`): a second
                                // edge when the name is defined elsewhere.
                                if let M::File(g) = target
                                    && def_file(&d).is_some_and(|f| f != g)
                                {
                                    out.import_file_as(g, imp.line, conf);
                                }
                            }
                        }
                    }
                }
                ImportForm::Glob => match target {
                    M::File(g) => {
                        out.import_file_as(g, imp.line, conf);
                        out.see_file(g);
                    }
                    M::Ns(_) => out.import_unresolved(),
                },
                _ => out.import_unresolved(),
            }
        }
    }

    /// A function or class defined inside a function or method is a local
    /// of it: no name reaches it from outside, and inside, the core's
    /// same-file step finds it by plain name first. A call through an
    /// attribute it was assigned to (`self.save_m2m = save_m2m`, then
    /// `formset.save_m2m()`) is not reached either: the attribute is
    /// untyped, so the name alone does not say the call reaches it (issue
    /// #461). Methods of such a class stay targets: they are reached
    /// through its instances, like any method.
    fn fallback_target(&self, _file: &FileInput, _r: &Reference, target: SymRef) -> bool {
        let f = self.repo.file(target.file);
        let Some(s) = f.symbols.get(target.sym as usize) else {
            return true;
        };
        let parent = s
            .parent
            .and_then(|p| f.symbols.get(p as usize))
            .map(|p| p.kind);
        !(f.lang == Lang::Python
            && matches!(s.kind, SymbolKind::Function | SymbolKind::Class)
            && matches!(parent, Some(SymbolKind::Function | SymbolKind::Method)))
    }

    fn resolve_ref(&self, file: &FileInput, r: &Reference, _bindings: &Bindings) -> Resolution {
        let Some(i) = self.idx(file) else {
            return Resolution::None;
        };
        if let Some(m) = self.resolve_typed_call(i, file, r) {
            return Resolution::One(Target::Symbol(m));
        }
        self.resolve_qualified(i, file, r)
    }
}

impl PyPrepared<'_> {
    /// A reference by its qualifier's names: imports, modules, a class's
    /// own members, `self.x()` on the enclosing class.
    fn resolve_qualified(&self, i: FileIdx, file: &FileInput, r: &Reference) -> Resolution {
        let mut st = Stack::new();
        let q = r.qualifier.trim();
        if q.is_empty() {
            return match self.name_def(i, &r.name, r.scope, &mut st) {
                // A definition of this file: the core's same-file step knows
                // the nested scopes.
                Def::Sym(s) if s.file == i => Resolution::None,
                d => self.answer(r.kind, d),
            };
        }
        if q == "self" || q == "cls" {
            return Self::enclosing_class(file, r.scope)
                .and_then(|c| self.class_member(SymRef { file: i, sym: c }, &r.name))
                .map_or(Resolution::None, |m| self.answer(r.kind, Def::Sym(m)));
        }
        let segs: Vec<&str> = q.split('.').collect();
        if !segs.iter().all(|s| is_ident(s)) {
            return Resolution::None;
        }
        let mut cur = self.name_def(i, segs[0], r.scope, &mut st);
        for s in &segs[1..] {
            cur = match cur {
                Def::Mod(g) => self.def_in(g, s, true, false, &mut st),
                Def::Ns(d) => self.ix.child(&d, s).map_or(Def::Unresolved, Def::from_m),
                Def::Sym(c) => self.class_member(c, s).map_or(Def::Unresolved, Def::Sym),
                Def::Outside => return Resolution::Outside,
                _ => return Resolution::None,
            };
        }
        let end = match cur {
            Def::Mod(g) => self.def_in(g, &r.name, true, false, &mut st),
            Def::Ns(d) => self
                .ix
                .child(&d, &r.name)
                .map_or(Def::Unresolved, Def::from_m),
            Def::Sym(c) => self
                .class_member(c, &r.name)
                .map_or(Def::Unresolved, Def::Sym),
            Def::Outside => Def::Outside,
            _ => Def::Unresolved,
        };
        self.answer(r.kind, end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_and_segments() {
        assert!(is_ident("a_b1"));
        assert!(!is_ident("1a"));
        assert!(!is_ident("a()"));
        assert_eq!(segments("a.b"), ["a", "b"]);
        assert!(segments("").is_empty());
    }

    #[test]
    fn kinds_a_reference_can_reach() {
        assert!(fits(RefKind::Call, SymbolKind::Class));
        assert!(!fits(RefKind::Call, SymbolKind::Constant));
        assert!(fits(RefKind::Inherit, SymbolKind::Class));
        assert!(!fits(RefKind::TypeUse, SymbolKind::Function));
    }
}
