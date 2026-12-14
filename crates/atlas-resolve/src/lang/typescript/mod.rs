//! The TypeScript and JavaScript resolver (SDD 18.3 step 2: "TypeScript
//! path mapping and package exports"), for `.ts`, `.tsx`, `.js` and their
//! module variants.
//!
//! - Specifiers lead to files through relative paths, `tsconfig.json` and
//!   `jsconfig.json` `paths` and `baseUrl` (with `extends`), and the
//!   `exports`, `main`, `module` and `types` of packages in the repository
//!   ([`specifier`]). Each import that reaches a file gives one `Imports`
//!   edge to it: Resolved, or Likely when a package entry was mapped back
//!   from a build output to source. Re-exports (`export ... from`) give
//!   edges from the re-exporting file too. A named import or re-export
//!   whose name is defined in another file (a symbol, or a default export
//!   when that file exports a symbol of the name or only one), reached through
//!   re-exports, also gives an edge to that file, at the same line and confidence (a
//!   barrel `index.ts` and the file behind it). Packages outside the
//!   repository are counted outside, assets (`./a.css`) as assets.
//! - Bindings: a named import is the export of that name in the target,
//!   followed through `export {a as b} from`, `export * from` and
//!   `export * as ns from` chains (depth 20, each (file, name) once) to the
//!   defining symbol. A namespace import, or `const x = require(..)`, binds
//!   the file: `ns.f()` resolves `f` among its exports. A destructured
//!   `require` is a named import. Names bound by an import from outside the
//!   repository resolve to outside.
//! - Default exports: the parse records which symbols are exported but not
//!   which one is `export default`. A default import is followed to the
//!   file; a reference through it is left to the core's unique-name step
//!   (Likely) when the file exports a symbol of that name, or is Possible
//!   for the file's only exported symbol of a fitting kind; otherwise it is
//!   not decided.
//! - A name the file defines is left to the core's same-file step. Calls
//!   on `this` and on typed values go through the receiver step first
//!   ([`receiver`], story #406), then to the fallbacks. Unbound names
//!   of the language and platform (`console.log`, `setTimeout`, `Math`) are
//!   outside.
//! - Not handled: declaration merging, module augmentation, `declare
//!   module`, triple-slash references, bundler aliases defined in code,
//!   `package.json` `imports` (`#x`). (`export { a }` of an imported name
//!   without `from` is a `ReExport` record from the parse.)

mod config;
mod jsonc;
mod packages;
mod receiver;
pub mod specifier;

use std::collections::BTreeMap;
use std::sync::Arc;

use atlas_core::{Confidence, ImportForm, Lang, Reference, SymbolKind};

use super::Manifests;
use crate::core::{
    Binding, Bindings, FileIdx, FileInput, FileMap, LangResolver, LangState, Owned, Prepared, Repo,
    Resolution, SymRef, Target, compatible,
};
pub use config::ConfigCounts;
use config::Configs;
use packages::Packages;
pub use specifier::{Miss, Rule, Spec};

/// The languages this resolver handles.
pub const LANGS: [Lang; 3] = [Lang::TypeScript, Lang::Tsx, Lang::JavaScript];

/// The longest re-export chain followed.
pub const MAX_REEXPORT_DEPTH: u32 = 20;

/// The TypeScript and JavaScript resolver. Holds the manifest texts of the
/// run (`package.json`, `tsconfig*.json`, `jsconfig*.json`).
pub struct TsResolver {
    manifests: Arc<Manifests>,
}

impl TsResolver {
    pub fn new(manifests: Arc<Manifests>) -> Self {
        TsResolver { manifests }
    }
}

impl LangResolver for TsResolver {
    fn lang(&self) -> &[Lang] {
        &LANGS
    }

    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a> {
        Box::new(Owned::new(
            Box::new(TsState::new(repo, &self.manifests)),
            repo,
        ))
    }

    fn state(&self, repo: &Repo) -> Option<Box<dyn LangState>> {
        Some(Box::new(TsState::new(repo, &self.manifests)))
    }
}

/// What the resolver found in a repository, for reports. Import counts are
/// per import record (`import d, {a} from 'm'` is two).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TsSurvey {
    /// TypeScript and JavaScript files.
    pub files: usize,
    pub configs: ConfigCounts,
    /// Packages of the repository (with a name).
    pub packages: usize,
    /// `package.json` texts that are not JSON.
    pub packages_malformed: u64,
    /// Import records read.
    pub imports: u64,
    /// Records that reached a file, by rule.
    pub by_rule: BTreeMap<Rule, u64>,
    /// Records leading out of the repository.
    pub outside: u64,
    /// Records importing an asset.
    pub assets: u64,
    /// Records not followed, by reason.
    pub unresolved: BTreeMap<Miss, u64>,
}

impl TsSurvey {
    /// Records that reached a file.
    pub fn resolved(&self) -> u64 {
        self.by_rule.values().sum()
    }
}

/// Survey the configs, packages and specifiers of `repo`.
pub fn survey(repo: &Repo, manifests: &Manifests) -> TsSurvey {
    TsState::new(repo, manifests).survey
}

fn is_js(l: Lang) -> bool {
    LANGS.contains(&l)
}

/// Where an exported name comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Src {
    /// A symbol of the file itself.
    Sym(u32),
    /// `export {name as x} from` the file.
    From(FileIdx, String),
    /// `export * as x from` the file.
    Namespace(FileIdx),
    /// Re-exported from outside the repository.
    Outside,
}

/// One file's exports: by exported name (sorted, stable), and the files
/// of its `export * from`.
#[derive(Debug, Default, PartialEq)]
struct FileExports {
    named: Vec<(String, Src)>,
    /// `None` for an `export *` from outside the repository.
    stars: Vec<Option<FileIdx>>,
}

/// What an exported name leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Found {
    Sym(SymRef),
    /// A file as a namespace.
    Namespace(FileIdx),
    /// The default export of a file (which symbol is not recorded).
    Default(FileIdx),
    Outside,
}

/// Prefix of the binding key of a default import's local name. Not a
/// possible identifier, so it never meets a real name.
const DEFAULT_KEY: &str = "\u{0}default\u{0}";

/// Names of the language, the browser, Node and test runners that a file
/// uses without importing: outside when unbound and not defined here.
fn is_global(name: &str) -> bool {
    matches!(
        name,
        "console"
            | "JSX"
            | "Math"
            | "JSON"
            | "Object"
            | "Array"
            | "Promise"
            | "Number"
            | "String"
            | "Boolean"
            | "Symbol"
            | "BigInt"
            | "Date"
            | "RegExp"
            | "Error"
            | "TypeError"
            | "RangeError"
            | "SyntaxError"
            | "Map"
            | "Set"
            | "WeakMap"
            | "WeakSet"
            | "WeakRef"
            | "Proxy"
            | "Reflect"
            | "Intl"
            | "Atomics"
            | "ArrayBuffer"
            | "DataView"
            | "Uint8Array"
            | "Uint8ClampedArray"
            | "Uint16Array"
            | "Uint32Array"
            | "Int8Array"
            | "Int16Array"
            | "Int32Array"
            | "Float32Array"
            | "Float64Array"
            | "globalThis"
            | "window"
            | "document"
            | "navigator"
            | "location"
            | "history"
            | "localStorage"
            | "sessionStorage"
            | "performance"
            | "crypto"
            | "process"
            | "Buffer"
            | "module"
            | "exports"
            | "require"
            | "URL"
            | "URLSearchParams"
            | "Blob"
            | "File"
            | "FileReader"
            | "FormData"
            | "Headers"
            | "Request"
            | "Response"
            | "Image"
            | "Event"
            | "CustomEvent"
            | "EventTarget"
            | "TextEncoder"
            | "TextDecoder"
            | "AbortController"
            | "Worker"
            | "WebSocket"
            | "ResizeObserver"
            | "MutationObserver"
            | "IntersectionObserver"
            | "DOMParser"
            | "XMLHttpRequest"
            | "setTimeout"
            | "setInterval"
            | "clearTimeout"
            | "clearInterval"
            | "setImmediate"
            | "queueMicrotask"
            | "requestAnimationFrame"
            | "cancelAnimationFrame"
            | "requestIdleCallback"
            | "structuredClone"
            | "fetch"
            | "parseInt"
            | "parseFloat"
            | "isNaN"
            | "isFinite"
            | "encodeURIComponent"
            | "decodeURIComponent"
            | "encodeURI"
            | "decodeURI"
            | "atob"
            | "btoa"
            | "alert"
            | "confirm"
            | "prompt"
            | "getComputedStyle"
            | "describe"
            | "it"
            | "test"
            | "expect"
            | "beforeEach"
            | "afterEach"
            | "beforeAll"
            | "afterAll"
            | "vi"
            | "jest"
    )
}

/// Whether `s` is a member of a type (a method, a field): not visible by
/// its bare name, so it does not hide an import.
fn is_member(file: &FileInput, s: &crate::core::SymbolIn) -> bool {
    s.parent
        .and_then(|p| file.symbols.get(p as usize))
        .is_some_and(|p| compatible(atlas_core::RefKind::TypeUse, p.kind))
}

/// The first segment of a qualifier when it is a plain dotted path.
fn first_segment(q: &str) -> Option<(&str, Vec<&str>)> {
    let segs: Vec<&str> = q.split('.').collect();
    let ident = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    };
    if segs.iter().all(|s| ident(s)) {
        Some((segs[0], segs[1..].to_vec()))
    } else {
        None
    }
}

/// The TypeScript and JavaScript resolver's state for one run: owned, so
/// it is kept between edits (story #416).
#[derive(Debug, PartialEq)]
struct TsState {
    /// What specifiers resolve against.
    lookup: Lookup,
    /// Per file, per import record: where the specifier leads.
    specs: Vec<Vec<Spec>>,
    exports: Vec<FileExports>,
    survey: TsSurvey,
    /// Supertypes, field and return types for the receiver step.
    types: receiver::Types,
}

/// The configs and packages specifiers resolve against. They come from
/// manifests and paths, which an update never changes, so two states'
/// lookups count as equal.
struct Lookup {
    configs: Configs,
    packages: Packages,
}

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lookup")
    }
}

impl PartialEq for Lookup {
    fn eq(&self, _: &Lookup) -> bool {
        true
    }
}

/// Add (`by` 1) or take away (`by` -1) one file's specifiers from the
/// survey; a count that reaches 0 leaves its map, as a fresh survey has no
/// such entry.
fn tally(survey: &mut TsSurvey, v: &[Spec], by: i64) {
    fn add<K: Ord>(m: &mut BTreeMap<K, u64>, k: K, by: i64) {
        let n = m.entry(k).or_default();
        *n = n.wrapping_add_signed(by);
        m.retain(|_, n| *n != 0);
    }
    survey.files = survey.files.wrapping_add_signed(by as isize);
    for s in v {
        survey.imports = survey.imports.wrapping_add_signed(by);
        match *s {
            Spec::File(_, rule) => add(&mut survey.by_rule, rule, by),
            Spec::Outside => survey.outside = survey.outside.wrapping_add_signed(by),
            Spec::Asset => survey.assets = survey.assets.wrapping_add_signed(by),
            Spec::Unresolved(m) => add(&mut survey.unresolved, m, by),
        }
    }
}

/// [`TsState`] bound to the repository it answers for.
struct TsPrepared<'a> {
    repo: &'a Repo<'a>,
    st: &'a TsState,
}

impl std::ops::Deref for TsPrepared<'_> {
    type Target = TsState;

    fn deref(&self) -> &TsState {
        self.st
    }
}

impl LangState for TsState {
    fn resolve_imports(&self, repo: &Repo, file: &FileInput, out: &mut Bindings) {
        TsPrepared { repo, st: self }.resolve_imports(file, out);
    }

    fn resolve_ref(
        &self,
        repo: &Repo,
        file: &FileInput,
        r: &Reference,
        bindings: &Bindings,
    ) -> Resolution {
        TsPrepared { repo, st: self }.resolve_ref(file, r, bindings)
    }

    fn value_receiver(&self, repo: &Repo, file: &FileInput, r: &Reference) -> bool {
        TsPrepared { repo, st: self }.value_receiver(file, r)
    }

    /// Only TypeScript and JavaScript files: configs and packages come from
    /// manifests and paths, specifiers from paths, exports and types from
    /// these files.
    fn reads(&self, lang: Lang) -> bool {
        is_js(lang)
    }

    /// Each changed file's specifiers and exports again; the configs and
    /// packages are kept; the types, which follow imports and exports
    /// across files, are built again.
    fn update(&mut self, old: &Repo, new: &Repo, changed: &[FileIdx]) -> bool {
        let _ = old;
        for &fi in changed {
            let f = new.file(fi);
            if is_js(f.lang) != is_js(old.file(fi).lang) {
                return false;
            }
            if !is_js(f.lang) {
                continue;
            }
            let r = specifier::Resolver {
                repo: new,
                configs: &self.lookup.configs,
                packages: &self.lookup.packages,
            };
            let v = file_specs(&r, f);
            tally(&mut self.survey, &self.specs[fi as usize], -1);
            tally(&mut self.survey, &v, 1);
            self.exports[fi as usize] = TsPrepared::file_exports(f, &v);
            self.specs[fi as usize] = v;
        }
        // As in `new`: built with no types.
        self.types = receiver::Types::default();
        self.types = TsPrepared {
            repo: new,
            st: self,
        }
        .types();
        true
    }

    /// The configs and packages kept (they come from manifests and units,
    /// whose changes relink everything); every file's specifiers resolved
    /// again against the new file list, since any specifier may now reach
    /// an added file or lose a removed one; exports, the survey and the
    /// types made again. With no TypeScript or JavaScript file, that is
    /// one empty entry per file.
    fn update_files(&mut self, old: &Repo, new: &Repo, map: &FileMap, changed: &[FileIdx]) -> bool {
        let _ = (old, map, changed);
        let r = specifier::Resolver {
            repo: new,
            configs: &self.lookup.configs,
            packages: &self.lookup.packages,
        };
        let mut survey = TsSurvey {
            configs: self.survey.configs,
            packages: self.survey.packages,
            packages_malformed: self.survey.packages_malformed,
            ..Default::default()
        };
        let specs: Vec<Vec<Spec>> = new
            .files()
            .iter()
            .map(|f| {
                if !is_js(f.lang) {
                    return Vec::new();
                }
                let v = file_specs(&r, f);
                tally(&mut survey, &v, 1);
                v
            })
            .collect();
        self.exports = new
            .files()
            .iter()
            .zip(&specs)
            .map(|(f, s)| TsPrepared::file_exports(f, s))
            .collect();
        self.specs = specs;
        self.survey = survey;
        self.types = receiver::Types::default();
        self.types = TsPrepared {
            repo: new,
            st: self,
        }
        .types();
        true
    }

    fn same(&self, other: &dyn LangState) -> bool {
        other.as_any().downcast_ref::<TsState>() == Some(self)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl TsState {
    fn new(repo: &Repo, manifests: &Manifests) -> Self {
        let configs = Configs::build(manifests);
        let packages = Packages::build(repo, manifests);
        let r = specifier::Resolver {
            repo,
            configs: &configs,
            packages: &packages,
        };
        let mut survey = TsSurvey {
            configs: configs.counts,
            packages: packages.len(),
            packages_malformed: packages.malformed,
            ..Default::default()
        };
        let mut specs = Vec::with_capacity(repo.files().len());
        for f in repo.files() {
            if !is_js(f.lang) {
                specs.push(Vec::new());
                continue;
            }
            let v = file_specs(&r, f);
            tally(&mut survey, &v, 1);
            specs.push(v);
        }
        let exports = repo
            .files()
            .iter()
            .zip(&specs)
            .map(|(f, s)| TsPrepared::file_exports(f, s))
            .collect();
        let mut st = TsState {
            lookup: Lookup { configs, packages },
            specs,
            exports,
            survey,
            types: receiver::Types::default(),
        };
        st.types = TsPrepared { repo, st: &st }.types();
        st
    }
}

/// Where each import record of `f` leads.
fn file_specs(r: &specifier::Resolver, f: &FileInput) -> Vec<Spec> {
    f.refs
        .imports
        .iter()
        .map(|i| r.resolve(f.path.as_bytes(), &i.module))
        .collect()
}

impl TsPrepared<'_> {
    fn file_exports(f: &FileInput, specs: &[Spec]) -> FileExports {
        let mut out = FileExports::default();
        if !is_js(f.lang) {
            return out;
        }
        for (i, s) in f.symbols.iter().enumerate() {
            if s.exported && s.parent.is_none() {
                out.named.push((s.name.clone(), Src::Sym(i as u32)));
            }
        }
        for (imp, spec) in f.refs.imports.iter().zip(specs) {
            if imp.form != ImportForm::ReExport {
                continue;
            }
            let target = match *spec {
                Spec::File(t, _) => Some(t),
                Spec::Outside => None,
                _ => continue,
            };
            if imp.names.is_empty() {
                out.stars.push(target);
                continue;
            }
            for n in &imp.names {
                let as_name = n.alias.clone().unwrap_or_else(|| n.name.clone());
                let src = match target {
                    None => Src::Outside,
                    Some(t) if n.name == "*" => Src::Namespace(t),
                    Some(t) => Src::From(t, n.name.clone()),
                };
                out.named.push((as_name, src));
            }
        }
        out.named.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn idx(&self, f: &FileInput) -> Option<FileIdx> {
        self.repo.file_index(f.path)
    }

    /// What `name` exported by `file` leads to, through re-export chains.
    fn lookup(&self, file: FileIdx, name: &str) -> Vec<Found> {
        let mut out = Vec::new();
        let mut seen = Vec::new();
        self.lookup_in(file, name, 0, &mut seen, &mut out);
        out.sort_unstable();
        out.dedup();
        out
    }

    fn lookup_in(
        &self,
        file: FileIdx,
        name: &str,
        depth: u32,
        seen: &mut Vec<(FileIdx, String)>,
        out: &mut Vec<Found>,
    ) {
        if depth > MAX_REEXPORT_DEPTH || seen.iter().any(|(f, n)| *f == file && n == name) {
            return;
        }
        seen.push((file, name.to_owned()));
        let Some(ex) = self.exports.get(file as usize) else {
            return;
        };
        let start = ex.named.partition_point(|(n, _)| n.as_str() < name);
        let entries = ex.named[start..]
            .iter()
            .take_while(|(n, _)| n == name)
            .map(|(_, s)| s);
        let mut any = false;
        for s in entries {
            any = true;
            match s {
                Src::Sym(i) => out.push(Found::Sym(SymRef { file, sym: *i })),
                Src::From(t, n) => self.lookup_in(*t, n, depth + 1, seen, out),
                Src::Namespace(t) => out.push(Found::Namespace(*t)),
                Src::Outside => out.push(Found::Outside),
            }
        }
        if any {
            return;
        }
        if name == "default" {
            out.push(Found::Default(file));
            return;
        }
        // `export *` does not pass on `default`.
        for &t in &ex.stars {
            match t {
                Some(t) => self.lookup_in(t, name, depth + 1, seen, out),
                // May come from the outside package.
                None => out.push(Found::Outside),
            }
        }
    }

    /// Bind `local` to what `found` holds, and make the defining files
    /// visible to the unique-name step.
    fn bind(&self, local: &str, found: &[Found], out: &mut Bindings) {
        for f in found {
            match *f {
                Found::Sym(s) => {
                    out.bind(local, Binding::Symbol(s));
                    out.see_file(s.file);
                }
                Found::Namespace(t) => out.bind(local, Binding::File(t)),
                Found::Default(t) => {
                    out.bind(&format!("{DEFAULT_KEY}{local}"), Binding::File(t));
                    out.see_file(t);
                }
                Found::Outside => out.bind(local, Binding::Unknown),
            }
        }
    }

    /// Whether file `d`'s default export, imported as `name`, is likely a
    /// symbol of `d`: it exports a top-level symbol named `name`, or exactly
    /// one top-level symbol (`export default MainMenu`). A default export
    /// of an expression (`React.memo(..)`) exports no symbol.
    fn default_is_symbol(&self, d: FileIdx, name: &str) -> bool {
        let mut exported = self
            .repo
            .file(d)
            .symbols
            .iter()
            .filter(|s| s.exported && s.parent.is_none());
        let first = exported.next();
        first.is_some_and(|f| f.name == name)
            || exported.clone().any(|s| s.name == name)
            || (first.is_some() && exported.next().is_none())
    }

    /// An `Imports` edge to each file other than `t` that defines a name
    /// the import of `t` found through re-exports: a symbol, or a default
    /// export that is likely a symbol ([`TsPrepared::default_is_symbol`]).
    fn defining_files(
        &self,
        t: FileIdx,
        name: &str,
        found: &[Found],
        line: u32,
        c: Confidence,
        out: &mut Bindings,
    ) {
        let mut files: Vec<FileIdx> = found
            .iter()
            .filter_map(|f| match *f {
                Found::Sym(s) => Some(s.file),
                Found::Default(d) if self.default_is_symbol(d, name) => Some(d),
                _ => None,
            })
            .filter(|&d| d != t)
            .collect();
        files.sort_unstable();
        files.dedup();
        for d in files {
            out.import_file_as(d, line, c);
        }
    }

    /// A reference through the default export of `t`, named `local` here.
    fn default_target(&self, t: FileIdx, r: &Reference, local: &str) -> Resolution {
        let f = self.repo.file(t);
        let fits: Vec<u32> = f
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, s)| s.exported && s.parent.is_none() && compatible(r.kind, s.kind))
            .map(|(i, _)| i as u32)
            .collect();
        if fits.iter().any(|&i| f.symbols[i as usize].name == local) {
            // The core's unique-name step finds it (Likely): the file is
            // visible to this one.
            return Resolution::None;
        }
        match fits.as_slice() {
            [i] => Resolution::Many(vec![Target::Symbol(SymRef { file: t, sym: *i })]),
            _ => Resolution::None,
        }
    }

    /// Symbols found, narrowed to what a reference of `r`'s kind can name.
    fn choose(&self, r: &Reference, found: &[Found]) -> Resolution {
        let mut ts: Vec<Target> = Vec::new();
        let mut outside = false;
        let mut defaults = Vec::new();
        for f in found {
            match *f {
                Found::Sym(s) if compatible(r.kind, self.repo.symbol(s).kind) => {
                    ts.push(Target::Symbol(s))
                }
                Found::Outside => outside = true,
                Found::Default(t) => defaults.push(t),
                _ => {}
            }
        }
        if ts.is_empty() && defaults.len() == 1 {
            return self.default_target(defaults[0], r, &r.name);
        }
        ts.sort_unstable();
        ts.dedup();
        match ts.len() {
            0 if outside => Resolution::Outside,
            0 => Resolution::None,
            1 => Resolution::One(ts[0]),
            _ => Resolution::Many(ts),
        }
    }

    /// Members named `name` of symbol `s` (a class's static method, a
    /// namespace's function).
    fn members(&self, s: SymRef, r: &Reference) -> Resolution {
        let f = self.repo.file(s.file);
        let ts: Vec<Target> = f
            .symbols
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                m.parent == Some(s.sym) && m.name == r.name && compatible(r.kind, m.kind)
            })
            .map(|(i, _)| {
                Target::Symbol(SymRef {
                    file: s.file,
                    sym: i as u32,
                })
            })
            .collect();
        match ts.len() {
            0 => Resolution::None,
            1 => Resolution::One(ts[0]),
            _ => Resolution::Many(ts),
        }
    }

    /// `name` through a qualifier path `rest` starting at file `t`.
    fn through_file(&self, mut t: FileIdx, rest: &[&str], r: &Reference) -> Resolution {
        for (i, seg) in rest.iter().enumerate() {
            let found = self.lookup(t, seg);
            if let [Found::Namespace(n)] = found.as_slice() {
                t = *n;
                continue;
            }
            if i + 1 == rest.len()
                && let [Found::Sym(s)] = found.as_slice()
            {
                return self.members(*s, r);
            }
            return if found.contains(&Found::Outside) {
                Resolution::Outside
            } else {
                Resolution::None
            };
        }
        self.choose(r, &self.lookup(t, &r.name))
    }

    fn unqualified(&self, file: &FileInput, r: &Reference, b: &Bindings) -> Resolution {
        if file
            .symbols
            .iter()
            .any(|s| s.name == r.name && compatible(r.kind, s.kind) && !is_member(file, s))
        {
            return Resolution::None;
        }
        let bound = b.get(&r.name);
        if !bound.is_empty() {
            let mut ts = Vec::new();
            let mut outside = false;
            for x in bound {
                match *x {
                    Binding::Symbol(s) if compatible(r.kind, self.repo.symbol(s).kind) => {
                        ts.push(Target::Symbol(s))
                    }
                    Binding::Symbol(_) => {}
                    // `const f = require('./f'); f()`: the file's export.
                    Binding::File(t) if ts.is_empty() && bound.len() == 1 => {
                        return self.default_target(t, r, &r.name);
                    }
                    Binding::File(_) => {}
                    Binding::Unknown => outside = true,
                }
            }
            return match ts.len() {
                0 if outside => Resolution::Outside,
                0 => Resolution::None,
                1 => Resolution::One(ts[0]),
                _ => Resolution::Many(ts),
            };
        }
        if let [Binding::File(t)] = b.get(&format!("{DEFAULT_KEY}{}", r.name)) {
            return self.default_target(*t, r, &r.name);
        }
        if is_global(&r.name) {
            return Resolution::Outside;
        }
        Resolution::None
    }
}

impl Prepared for TsPrepared<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        let Some(idx) = self.idx(file) else { return };
        let specs = &self.specs[idx as usize];
        for (imp, spec) in file.refs.imports.iter().zip(specs) {
            let reexport = imp.form == ImportForm::ReExport;
            match *spec {
                Spec::File(t, rule) => {
                    let c = if rule == Rule::PackageMapped {
                        Confidence::Likely
                    } else {
                        Confidence::Resolved
                    };
                    out.import_file_as(t, imp.line, c);
                    if reexport {
                        // The re-exported definitions are this file's API.
                        if imp.names.is_empty() {
                            out.see_file(t);
                        }
                        for n in imp.names.iter().filter(|n| n.name != "*") {
                            let found = self.lookup(t, &n.name);
                            for f in &found {
                                if let Found::Sym(s) = *f {
                                    out.see_file(s.file);
                                }
                            }
                            let as_name = n.alias.as_deref().unwrap_or(&n.name);
                            self.defining_files(t, as_name, &found, imp.line, c, out);
                        }
                        continue;
                    }
                    for n in &imp.names {
                        let local = n.alias.as_deref().unwrap_or(&n.name);
                        if n.name == "*" {
                            out.bind(local, Binding::File(t));
                        } else {
                            let found = self.lookup(t, &n.name);
                            self.defining_files(t, &n.name, &found, imp.line, c, out);
                            self.bind(local, &found, out);
                        }
                    }
                }
                Spec::Outside => {
                    out.import_outside();
                    if !reexport {
                        for n in &imp.names {
                            out.bind(n.alias.as_deref().unwrap_or(&n.name), Binding::Unknown);
                        }
                    }
                }
                Spec::Asset => out.import_asset(),
                Spec::Unresolved(_) => out.import_unresolved(),
            }
        }
    }

    fn resolve_ref(&self, file: &FileInput, r: &Reference, b: &Bindings) -> Resolution {
        let res = self.receiver_call(file, r, b);
        if res != Resolution::None {
            return res;
        }
        if r.qualifier.is_empty() {
            return self.unqualified(file, r, b);
        }
        let Some((first, rest)) = first_segment(&r.qualifier) else {
            return Resolution::None;
        };
        let bound = b.get(first);
        // A name the file defines is the core's, unless it is the constant
        // an import binds (`const m = require('./m')`).
        let defined = file.symbols.iter().any(|s| {
            s.name == first
                && !is_member(file, s)
                && !(s.kind == SymbolKind::Constant && !bound.is_empty())
        });
        if matches!(first, "this" | "super") || defined {
            return Resolution::None;
        }
        if let [x] = bound {
            return match *x {
                Binding::File(t) => self.through_file(t, &rest, r),
                Binding::Symbol(s) if rest.is_empty() => self.members(s, r),
                Binding::Symbol(_) => Resolution::None,
                Binding::Unknown => Resolution::Outside,
            };
        }
        if bound.contains(&Binding::Unknown) {
            return Resolution::Outside;
        }
        if !bound.is_empty() {
            return Resolution::None;
        }
        if let [Binding::File(t)] = b.get(&format!("{DEFAULT_KEY}{first}")) {
            // `import m from './m'; m.f()`: a CommonJS object or a
            // namespace-like default.
            // `import Foo from './Foo'; Foo.create()`: a member of the
            // exported symbol of that name first.
            if rest.is_empty() {
                let f = self.repo.file(*t);
                if let Some(i) = f
                    .symbols
                    .iter()
                    .position(|s| s.exported && s.parent.is_none() && s.name == first)
                {
                    let m = self.members(
                        SymRef {
                            file: *t,
                            sym: i as u32,
                        },
                        r,
                    );
                    if m != Resolution::None {
                        return m;
                    }
                }
            }
            return self.through_file(*t, &rest, r);
        }
        if is_global(first) {
            return Resolution::Outside;
        }
        Resolution::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qualifier_segments() {
        assert_eq!(first_segment("a.b.c"), Some(("a", vec!["b", "c"])));
        assert_eq!(first_segment("ns"), Some(("ns", vec![])));
        assert_eq!(first_segment("a().b"), None);
        assert_eq!(first_segment("a[0]"), None);
        assert_eq!(first_segment(""), None);
    }

    #[test]
    fn globals() {
        assert!(is_global("console"));
        assert!(is_global("setTimeout"));
        assert!(!is_global("render"));
    }

    fn import(
        module: &str,
        form: ImportForm,
        names: &[(&str, Option<&str>)],
    ) -> atlas_core::Import {
        atlas_core::Import {
            module: module.into(),
            form,
            level: 0,
            names: names
                .iter()
                .map(|(n, a)| atlas_core::ImportedName {
                    name: (*n).into(),
                    alias: a.map(Into::into),
                })
                .collect(),
            scope: None,
            line: 1,
        }
    }

    fn sym(name: &str) -> crate::core::SymbolIn {
        crate::core::SymbolIn {
            id: atlas_core::NodeId::from_i64(name.len() as i64 + 1000),
            name: name.into(),
            qualified: name.into(),
            kind: SymbolKind::Function,
            parent: None,
            exported: true,
            start_line: 1,
            end_line: 1,
        }
    }

    #[test]
    fn re_export_chains_and_cycles() {
        use atlas_core::{FileRefs, NodeId, NodeKind, RepoPath};
        let paths: Vec<RepoPath> = ["a.ts", "b.ts", "c.ts", "d.ts", "x.ts", "y.ts", "z.ts"]
            .iter()
            .map(|p| RepoPath::try_from(*p).unwrap())
            .collect();
        let refs: Vec<FileRefs> = vec![
            // a: `export { f as g } from './b'`
            FileRefs {
                imports: vec![import("./b", ImportForm::ReExport, &[("f", Some("g"))])],
                ..FileRefs::default()
            },
            // b: `export * from './c'`
            FileRefs {
                imports: vec![import("./c", ImportForm::ReExport, &[])],
                ..FileRefs::default()
            },
            // c: `export { f } from './d'`
            FileRefs {
                imports: vec![import("./d", ImportForm::ReExport, &[("f", None)])],
                ..FileRefs::default()
            },
            FileRefs::default(),
            // x and y: `export *` from each other.
            FileRefs {
                imports: vec![import("./y", ImportForm::ReExport, &[])],
                ..FileRefs::default()
            },
            FileRefs {
                imports: vec![import("./x", ImportForm::ReExport, &[])],
                ..FileRefs::default()
            },
            // z: `export * from 'lodash-es'`.
            FileRefs {
                imports: vec![import("lodash-es", ImportForm::ReExport, &[])],
                ..FileRefs::default()
            },
        ];
        let d_syms = vec![sym("f")];
        let files = paths
            .iter()
            .zip(&refs)
            .enumerate()
            .map(|(i, (p, r))| FileInput {
                file: NodeId::derive(p, "", NodeKind::File),
                path: p,
                lang: Lang::TypeScript,
                unit: None,
                flags: Default::default(),
                symbols: if i == 3 { &d_syms } else { &[] },
                refs: r,
            })
            .collect();
        let repo = Repo::new(files, Vec::new()).unwrap();
        let st = TsState::new(&repo, &Manifests::new());
        let p = TsPrepared {
            repo: &repo,
            st: &st,
        };
        let d_f = Found::Sym(SymRef { file: 3, sym: 0 });
        // Three steps: a -> b -> c -> d.
        assert_eq!(p.lookup(0, "g"), vec![d_f]);
        assert!(p.lookup(0, "f").is_empty());
        assert_eq!(p.lookup(1, "f"), vec![d_f]);
        // `export *` does not pass on `default`.
        assert_eq!(p.lookup(1, "default"), vec![Found::Default(1)]);
        // A cycle with a missing name terminates.
        assert!(p.lookup(4, "nope").is_empty());
        // A name that may come from an outside `export *`.
        assert_eq!(p.lookup(6, "debounce"), vec![Found::Outside]);
        assert_eq!(p.survey.imports, 6);
        assert_eq!(p.survey.by_rule[&Rule::Relative], 5);
    }
}
