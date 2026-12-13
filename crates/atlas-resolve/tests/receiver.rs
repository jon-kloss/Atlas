//! The receiver step (story #305) on hand-built inputs, with a small
//! language resolver whose types are found by name alone.

use atlas_core::{
    BindingKind, Confidence, EdgeKind, FileRefs, Lang, NodeFlags, NodeId, NodeKind, RefKind,
    Reference, RepoPath, SymbolKind, TypeBinding,
};
use atlas_resolve::core::{
    Bindings, FileEdges, FileInput, LangResolver, Prepared, ReceiverHooks, Registry, Repo,
    Resolution, SymRef, SymbolIn, TypeGraph, resolve_all, resolve_receiver,
};

struct F {
    path: RepoPath,
    symbols: Vec<SymbolIn>,
    refs: FileRefs,
}

fn rp(p: &str) -> RepoPath {
    RepoPath::from_bytes(p.as_bytes().to_vec()).unwrap()
}

impl F {
    fn clone_files(&self) -> F {
        F {
            path: self.path.clone(),
            symbols: self.symbols.clone(),
            refs: self.refs.clone(),
        }
    }

    fn new(p: &str) -> Self {
        F {
            path: rp(p),
            symbols: Vec::new(),
            refs: FileRefs::default(),
        }
    }

    /// A symbol named `q` (short name after the last `.`).
    fn sym(mut self, q: &str, kind: SymbolKind, parent: Option<u32>) -> Self {
        let line = self.symbols.len() as u32 * 10 + 1;
        self.symbols.push(SymbolIn {
            id: NodeId::derive(&self.path, q, NodeKind::Symbol),
            name: q.rsplit('.').next().unwrap().to_owned(),
            qualified: q.to_owned(),
            kind,
            parent,
            exported: true,
            start_line: line,
            end_line: line + 9,
        });
        self
    }

    fn inherit(mut self, scope: u32, base: &str) -> Self {
        self.refs.refs.push(Reference {
            kind: RefKind::Inherit,
            name: base.into(),
            qualifier: String::new(),
            scope: Some(scope),
            line: 1,
            col: 0,
        });
        self
    }

    fn call(mut self, scope: u32, qualifier: &str, name: &str, line: u32) -> Self {
        self.refs.refs.push(Reference {
            kind: RefKind::Call,
            name: name.into(),
            qualifier: qualifier.into(),
            scope: Some(scope),
            line,
            col: 0,
        });
        self
    }

    fn bind(mut self, scope: u32, name: &str, ty: &str, line: u32, kind: BindingKind) -> Self {
        self.refs.bindings.push(TypeBinding {
            scope: Some(scope),
            name: name.into(),
            type_name: ty.into(),
            type_qualifier: String::new(),
            line,
            kind,
        });
        self
    }
}

fn repo(files: &[F]) -> Repo<'_> {
    let inputs = files
        .iter()
        .map(|f| FileInput {
            file: NodeId::derive(&f.path, "", NodeKind::File),
            path: &f.path,
            lang: Lang::Python,
            // One unit, so the fallbacks see every file.
            unit: Some(NodeId(1)),
            flags: NodeFlags::EMPTY,
            symbols: &f.symbols,
            refs: &f.refs,
        })
        .collect();
    Repo::new(inputs, Vec::new()).unwrap()
}

/// Types by name over the whole repository; methods are children.
struct Toy;

struct ToyPrepared<'a> {
    repo: &'a Repo<'a>,
    graph: TypeGraph,
}

fn is_type(k: SymbolKind) -> bool {
    matches!(k, SymbolKind::Class | SymbolKind::Interface)
}

impl ToyPrepared<'_> {
    fn type_named(&self, name: &str) -> Option<SymRef> {
        let mut found = Vec::new();
        for (fi, f) in self.repo.files().iter().enumerate() {
            for (si, s) in f.symbols.iter().enumerate() {
                if s.name == name && is_type(s.kind) {
                    found.push(SymRef {
                        file: fi as u32,
                        sym: si as u32,
                    });
                }
            }
        }
        (found.len() == 1).then(|| found[0])
    }
}

impl ReceiverHooks for ToyPrepared<'_> {
    fn type_of(&self, _file: &FileInput, b: &TypeBinding) -> Option<SymRef> {
        self.type_named(&b.type_name)
    }

    fn own_methods(&self, t: SymRef, name: &str) -> Vec<SymRef> {
        let f = self.repo.file(t.file);
        (0..f.symbols.len() as u32)
            .filter(|&i| {
                let s = &f.symbols[i as usize];
                s.parent == Some(t.sym) && s.name == name && s.kind == SymbolKind::Method
            })
            .map(|sym| SymRef { file: t.file, sym })
            .collect()
    }
}

impl LangResolver for Toy {
    fn lang(&self) -> &[Lang] {
        &[Lang::Python]
    }

    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a> {
        let mut p = ToyPrepared {
            repo,
            graph: TypeGraph::default(),
        };
        let mut g = TypeGraph::default();
        for (fi, f) in repo.files().iter().enumerate() {
            for r in f.refs.refs.iter().filter(|r| r.kind == RefKind::Inherit) {
                if let (Some(s), Some(sup)) = (r.scope, p.type_named(&r.name)) {
                    g.add_super(
                        SymRef {
                            file: fi as u32,
                            sym: s,
                        },
                        sup,
                    );
                }
            }
        }
        g.add_fields(repo, &p, |_| true);
        g.finish(repo);
        p.graph = g;
        Box::new(p)
    }
}

impl Prepared for ToyPrepared<'_> {
    fn resolve_imports(&self, _file: &FileInput, _out: &mut Bindings) {}

    fn resolve_ref(&self, file: &FileInput, r: &Reference, _b: &Bindings) -> Resolution {
        resolve_receiver(self.repo, self, &self.graph, file, r)
    }
}

fn run(files: &[F]) -> (Vec<FileEdges>, std::collections::HashMap<NodeId, String>) {
    let repo = repo(files);
    let mut reg = Registry::baseline();
    reg.register(Box::new(Toy));
    let out = resolve_all(&repo, &reg, 1);
    let mut names = std::collections::HashMap::new();
    for f in repo.files() {
        for s in f.symbols {
            names.insert(s.id, s.qualified.clone());
        }
    }
    (out, names)
}

/// Calls edges as `src -> dst Confidence`, sorted.
fn calls(files: &[F]) -> Vec<String> {
    let (out, n) = run(files);
    let mut v: Vec<String> = out
        .iter()
        .flat_map(|f| &f.edges)
        .filter(|e| e.kind == EdgeKind::Calls)
        .map(|e| format!("{} -> {} {:?}", n[&e.src], n[&e.dst], e.confidence))
        .collect();
    v.sort();
    v
}

use BindingKind::{Constructed as C, Field as Fd, Local as L, Param as P};
use SymbolKind::{Class, Function, Interface, Method};

/// `lib.py`: Store with `get`, Cache with `get`, so a call `x.get()` with
/// no known type is ambiguous (two Possible candidates).
fn lib() -> F {
    F::new("lib.py")
        .sym("Store", Class, None) // 0
        .sym("Store.get", Method, Some(0)) // 1
        .sym("Cache", Class, None) // 2
        .sym("Cache.get", Method, Some(2)) // 3
}

#[test]
fn parameter_and_constructed_types() {
    let user = F::new("user.py")
        .sym("f", Function, None)
        .bind(0, "x", "Store", 1, P)
        .call(0, "x", "get", 2)
        .sym("g", Function, None)
        .bind(1, "y", "Cache", 11, C)
        .call(1, "y", "get", 12);
    assert_eq!(
        calls(&[lib(), user]),
        ["f -> Store.get Resolved", "g -> Cache.get Resolved"]
    );
}

#[test]
fn rebinding_and_unknown_types_fall_back() {
    let fallback = ["Cache.get", "Store.get"].map(|t| format!("h -> {t} Possible"));
    // Bound twice by constructors: the constructed rule does not apply.
    let twice = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 1, C)
        .bind(0, "x", "Cache", 2, C)
        .call(0, "x", "get", 3);
    assert_eq!(calls(&[lib(), twice]), fallback);
    // A later binding with no type written hides the parameter's type.
    let hidden = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 1, P)
        .bind(0, "x", "", 2, L)
        .call(0, "x", "get", 3);
    assert_eq!(calls(&[lib(), hidden]), fallback);
    // A type that is not in the repository.
    let unknown = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Missing", 1, P)
        .call(0, "x", "get", 3);
    assert_eq!(calls(&[lib(), unknown]), fallback);
    // A binding after the call does not count; nor does a chained call.
    let later = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 5, L)
        .call(0, "x", "get", 3)
        .call(0, "x.other()", "get", 6);
    // (Edges of one source and target merge.)
    assert_eq!(calls(&[lib(), later]), fallback);
}

#[test]
fn a_local_holds_after_its_line_and_later_bindings_do_not_count() {
    // `let x: Cache = x.get()` on line 2: the call sees the parameter.
    let own = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 1, P)
        .bind(0, "x", "Cache", 2, L)
        .call(0, "x", "get", 2);
    assert_eq!(calls(&[lib(), own]), ["h -> Store.get Resolved"]);
    // A constructed local, then the call, then another binding later.
    let later = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 1, C)
        .call(0, "x", "get", 2)
        .bind(0, "x", "Cache", 3, C);
    assert_eq!(calls(&[lib(), later]), ["h -> Store.get Resolved"]);
}

#[test]
fn later_annotation_shadows_earlier() {
    let user = F::new("user.py")
        .sym("h", Function, None)
        .bind(0, "x", "Store", 1, P)
        .bind(0, "x", "Cache", 2, L)
        .call(0, "x", "get", 3);
    assert_eq!(calls(&[lib(), user]), ["h -> Cache.get Resolved"]);
}

#[test]
fn fields_self_and_supertypes() {
    let f = F::new("app.py")
        .sym("Base", Class, None) // 0
        .sym("Base.save", Method, Some(0)) // 1
        .sym("App", Class, None) // 2
        .inherit(2, "Base")
        .bind(2, "store", "Store", 25, Fd)
        .sym("App.run", Method, Some(2)) // 3
        .bind(3, "self", "App", 31, P)
        .call(3, "self", "save", 32)
        .call(3, "self.store", "get", 33)
        .call(3, "self.missing", "get", 34);
    // `self.missing.get()` falls back to both `get`s; its Possible edge to
    // `Store.get` merges with the Resolved one of `self.store.get()`.
    assert_eq!(
        calls(&[lib(), f.clone_files()]),
        [
            "App.run -> Base.save Resolved",
            "App.run -> Cache.get Possible",
            "App.run -> Store.get Resolved"
        ]
    );
    let (out, _) = run(&[lib(), f]);
    let stats = atlas_resolve::core::total_stats(&out);
    let c = stats.refs[&(Lang::Python, RefKind::Call)];
    assert_eq!(c.by_confidence[Confidence::Resolved.value() as usize], 2);
    assert_eq!(c.by_confidence[Confidence::Possible.value() as usize], 1);
}

#[test]
fn two_supertypes_with_the_method_give_up() {
    let f = F::new("app.py")
        .sym("A", Class, None)
        .sym("A.m", Method, Some(0))
        .sym("B", Class, None)
        .sym("B.m", Method, Some(2))
        .sym("C", Class, None) // 4
        .inherit(4, "A")
        .inherit(4, "B")
        .sym("use", Function, None) // 5
        .bind(5, "c", "C", 51, P)
        .call(5, "c", "m", 52);
    assert_eq!(calls(&[f]), ["use -> A.m Possible", "use -> B.m Possible"]);
}

/// An interface with `n` implementations, each with `m`, and a call
/// through the interface.
fn shapes(n: usize) -> F {
    let mut f = F::new("shapes.py")
        .sym("Shape", Interface, None)
        .sym("Shape.m", Method, Some(0));
    for i in 0..n {
        let k = f.symbols.len() as u32;
        f = f
            .sym(&format!("S{i}"), Class, None)
            .inherit(k, "Shape")
            .sym(&format!("S{i}.m"), Method, Some(k));
    }
    let u = f.symbols.len() as u32;
    f.sym("use", Function, None)
        .bind(u, "s", "Shape", 1000, P)
        .call(u, "s", "m", 1001)
}

#[test]
fn interface_calls_reach_each_implementation() {
    assert_eq!(
        calls(&[shapes(2)]),
        [
            "use -> S0.m Possible",
            "use -> S1.m Possible",
            "use -> Shape.m Resolved"
        ]
    );
    // Over the candidate cap: the interface method alone.
    assert_eq!(calls(&[shapes(9)]), ["use -> Shape.m Resolved"]);
    // The reference counts once, as Resolved.
    let (out, _) = run(&[shapes(2)]);
    let stats = atlas_resolve::core::total_stats(&out);
    let c = stats.refs[&(Lang::Python, RefKind::Call)];
    assert_eq!(c.by_confidence[Confidence::Resolved.value() as usize], 1);
    assert_eq!(c.by_confidence[Confidence::Possible.value() as usize], 0);
}
