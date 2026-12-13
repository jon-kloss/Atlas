//! The resolver core on hand-built inputs.

use atlas_core::{
    Confidence, EdgeKind, FileRefs, Import, ImportForm, Lang, NodeFlags, NodeId, NodeKind, RefKind,
    Reference, RepoPath, SymbolKind,
};
use atlas_resolve::core::{
    Bindings, EdgeOut, FileEdges, FileInput, LangResolver, Prepared, PreparedSet, Registry, Repo,
    Resolution, SymRef, SymbolIn, SymbolTable, Target, resolve_all, resolve_file, total_stats,
};

/// An owned file, borrowed into a [`FileInput`].
struct F {
    path: RepoPath,
    lang: Lang,
    unit: Option<NodeId>,
    symbols: Vec<SymbolIn>,
    refs: FileRefs,
}

fn path(p: &str) -> RepoPath {
    RepoPath::from_bytes(p.as_bytes().to_vec()).unwrap()
}

fn file_id(p: &str) -> NodeId {
    NodeId::derive(&path(p), "", NodeKind::File)
}

fn sym_id(p: &str, q: &str, ordinal: u32) -> NodeId {
    if ordinal == 0 {
        NodeId::derive(&path(p), q, NodeKind::Symbol)
    } else {
        NodeId::derive_salted(&path(p), q, NodeKind::Symbol, ordinal)
    }
}

impl F {
    fn new(p: &str) -> Self {
        F {
            path: path(p),
            lang: Lang::Rust,
            unit: None,
            symbols: Vec::new(),
            refs: FileRefs::default(),
        }
    }

    fn lang(mut self, l: Lang) -> Self {
        self.lang = l;
        self
    }

    fn unit(mut self, u: u64) -> Self {
        self.unit = Some(NodeId(u));
        self
    }

    fn p(&self) -> String {
        String::from_utf8(self.path.as_bytes().to_vec()).unwrap()
    }

    /// Add a symbol; `qualified` is split on `::` for the short name.
    fn sym(mut self, qualified: &str, kind: SymbolKind, parent: Option<u32>) -> Self {
        let ordinal = self
            .symbols
            .iter()
            .filter(|s| s.qualified == qualified)
            .count() as u32;
        let id = sym_id(&self.p(), qualified, ordinal);
        let line = self.symbols.len() as u32 * 10 + 1;
        self.symbols.push(SymbolIn {
            id,
            name: Lang::Rust.short_name(qualified).to_owned(),
            qualified: qualified.to_owned(),
            kind,
            parent,
            exported: true,
            start_line: line,
            end_line: line + 9,
        });
        self
    }

    fn r(
        mut self,
        kind: RefKind,
        qualifier: &str,
        name: &str,
        scope: Option<u32>,
        line: u32,
    ) -> Self {
        self.refs.refs.push(Reference {
            kind,
            name: name.to_owned(),
            qualifier: qualifier.to_owned(),
            scope,
            line,
            col: 0,
        });
        self
    }

    fn call(self, name: &str, scope: Option<u32>, line: u32) -> Self {
        self.r(RefKind::Call, "", name, scope, line)
    }

    fn import(mut self, module: &str, line: u32) -> Self {
        self.refs.imports.push(Import {
            module: module.to_owned(),
            form: ImportForm::Named,
            level: 0,
            names: Vec::new(),
            scope: None,
            line,
        });
        self
    }

    fn input(&self) -> FileInput<'_> {
        FileInput {
            file: file_id(&self.p()),
            path: &self.path,
            lang: self.lang,
            unit: self.unit,
            flags: NodeFlags::EMPTY,
            symbols: &self.symbols,
            refs: &self.refs,
        }
    }
}

fn repo(files: &[F]) -> Repo<'_> {
    Repo::new(files.iter().map(F::input).collect(), Vec::new()).unwrap()
}

fn all_edges(out: &[FileEdges]) -> Vec<EdgeOut> {
    out.iter().flat_map(|f| f.edges.iter().copied()).collect()
}

fn s(p: &str, q: &str) -> NodeId {
    sym_id(p, q, 0)
}

fn e(src: NodeId, dst: NodeId, kind: EdgeKind, c: Confidence, count: u32) -> EdgeOut {
    EdgeOut {
        src,
        dst,
        kind,
        confidence: c,
        count,
    }
}

fn sorted(mut v: Vec<EdgeOut>) -> Vec<EdgeOut> {
    v.sort_by_key(|e| (e.src.as_i64(), e.dst.as_i64(), e.kind));
    v
}

#[test]
fn baseline_unique_three_and_none() {
    let files = [
        F::new("a.rs")
            .sym("main", SymbolKind::Function, None)
            .call("once", Some(0), 2)
            .call("thrice", Some(0), 3)
            .call("nowhere", Some(0), 4),
        F::new("b.rs").sym("once", SymbolKind::Function, None).sym(
            "thrice",
            SymbolKind::Function,
            None,
        ),
        F::new("c.rs").sym("thrice", SymbolKind::Function, None),
        F::new("d.rs").sym("thrice", SymbolKind::Method, None),
    ];
    let r = repo(&files);
    let out = resolve_all(&r, &Registry::baseline(), 1);
    let main = s("a.rs", "main");
    let want = sorted(vec![
        e(
            main,
            s("b.rs", "once"),
            EdgeKind::Calls,
            Confidence::Likely,
            1,
        ),
        e(
            main,
            s("b.rs", "thrice"),
            EdgeKind::Calls,
            Confidence::Possible,
            1,
        ),
        e(
            main,
            s("c.rs", "thrice"),
            EdgeKind::Calls,
            Confidence::Possible,
            1,
        ),
        e(
            main,
            s("d.rs", "thrice"),
            EdgeKind::Calls,
            Confidence::Possible,
            1,
        ),
    ]);
    assert_eq!(all_edges(&out), want);
    let t = total_stats(&out).kind_totals(RefKind::Call);
    assert_eq!(t.seen, 3);
    assert_eq!(t.at(Confidence::Likely), 1);
    assert_eq!(t.at(Confidence::Possible), 1);
    assert_eq!(t.unresolved, 1);
}

#[test]
fn same_file_innermost_scope_first() {
    // 0 helper (top), 1 outer, 2 outer::helper (nested in outer),
    // 3 outer::inner (nested in outer).
    let f = F::new("a.rs")
        .sym("helper", SymbolKind::Function, None)
        .sym("outer", SymbolKind::Function, None)
        .sym("outer::helper", SymbolKind::Function, Some(1))
        .sym("outer::inner", SymbolKind::Function, Some(1))
        .call("helper", Some(3), 5) // from inner: outer::helper
        .call("helper", None, 6) // top level: helper
        .call("outer", Some(3), 7); // from inner: outer
    // Another file defines `helper` too: the same-file answer wins.
    let g = F::new("b.rs").sym("helper", SymbolKind::Function, None);
    let files = [f, g];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    let a = file_id("a.rs");
    let inner = s("a.rs", "outer::inner");
    let want = sorted(vec![
        e(
            inner,
            s("a.rs", "outer::helper"),
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        ),
        e(
            a,
            s("a.rs", "helper"),
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        ),
        e(
            inner,
            s("a.rs", "outer"),
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        ),
    ]);
    assert_eq!(all_edges(&out), want);
}

#[test]
fn self_and_type_qualifiers_find_members() {
    // 0 Foo, 1 Foo::new (in Foo), 2 Foo::run (in Foo), 3 make, 4 new (top).
    let f = F::new("a.rs")
        .sym("Foo", SymbolKind::Struct, None)
        .sym("Foo::new", SymbolKind::Method, Some(0))
        .sym("Foo::run", SymbolKind::Method, Some(0))
        .sym("make", SymbolKind::Function, None)
        .sym("new", SymbolKind::Function, None)
        .r(RefKind::Call, "self", "new", Some(2), 20) // Foo::new
        .r(RefKind::Call, "Foo", "new", Some(3), 30) // Foo::new
        .r(RefKind::Call, "self", "make", Some(2), 21) // not a member: falls through
        .r(RefKind::TypeUse, "", "Foo", Some(3), 31);
    let files = [f];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    let run = s("a.rs", "Foo::run");
    let make = s("a.rs", "make");
    let fnew = s("a.rs", "Foo::new");
    let want = sorted(vec![
        e(run, fnew, EdgeKind::Calls, Confidence::Resolved, 1),
        e(make, fnew, EdgeKind::Calls, Confidence::Resolved, 1),
        // `self.make()` is not a member of Foo and `make` is a free
        // function: no edge.
        e(
            make,
            s("a.rs", "Foo"),
            EdgeKind::UsesType,
            Confidence::Resolved,
            1,
        ),
    ]);
    assert_eq!(sorted(all_edges(&out)), want);
    assert_eq!(total_stats(&out).kind_totals(RefKind::Call).unresolved, 1);
}

#[test]
fn plain_names_do_not_see_members_and_self_stops_at_the_nearest_type() {
    // 0 Foo, 1 Foo::run (in Foo), 2 Foo::helper (in Foo), 3 Outer,
    // 4 Outer::go (in Outer), 5 Outer::Inner (in Outer),
    // 6 Outer::Inner::m (in Inner).
    let f = F::new("a.rs")
        .sym("Foo", SymbolKind::Struct, None)
        .sym("Foo::run", SymbolKind::Method, Some(0))
        .sym("Foo::helper", SymbolKind::Method, Some(0))
        .sym("Outer", SymbolKind::Class, None)
        .sym("Outer::go", SymbolKind::Method, Some(3))
        .sym("Outer::Inner", SymbolKind::Class, Some(3))
        .sym("Outer::Inner::m", SymbolKind::Method, Some(5))
        .call("helper", Some(1), 10) // plain: not Foo::helper by scope
        .r(RefKind::Call, "self", "go", Some(6), 20); // Inner has no go
    let g = F::new("b.rs").sym("helper", SymbolKind::Function, None);
    let files = [f, g];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    // Neither is found by the same-file step, so neither is Resolved: the
    // name steps give both `helper`s as candidates, and `self.go()` only
    // members named `go` (Outer::go, Likely: it could be inherited).
    let run = s("a.rs", "Foo::run");
    let want = sorted(vec![
        e(
            run,
            s("a.rs", "Foo::helper"),
            EdgeKind::Calls,
            Confidence::Possible,
            1,
        ),
        e(
            run,
            s("b.rs", "helper"),
            EdgeKind::Calls,
            Confidence::Possible,
            1,
        ),
        e(
            s("a.rs", "Outer::Inner::m"),
            s("a.rs", "Outer::go"),
            EdgeKind::Calls,
            Confidence::Likely,
            1,
        ),
    ]);
    assert_eq!(all_edges(&out), want);
}

#[test]
fn recursion_in_a_later_cfg_variant_is_a_self_reference() {
    let files = [F::new("a.rs")
        .sym("go", SymbolKind::Function, None)
        .sym("go", SymbolKind::Function, None)
        .call("go", Some(0), 2)
        .call("go", Some(1), 12)];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    assert!(all_edges(&out).is_empty());
    assert_eq!(total_stats(&out).ref_totals().self_refs, 2);
}

#[test]
fn kinds_must_be_compatible() {
    let files = [
        F::new("a.rs")
            .call("Point", None, 1)
            .r(RefKind::TypeUse, "", "Point", None, 2)
            .r(RefKind::Inherit, "", "Point", None, 3),
        F::new("b.rs").sym("Point", SymbolKind::Struct, None),
    ];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    let want = vec![e(
        file_id("a.rs"),
        s("b.rs", "Point"),
        EdgeKind::UsesType,
        Confidence::Likely,
        1,
    )];
    assert_eq!(all_edges(&out), want);
    let st = total_stats(&out);
    assert_eq!(st.kind_totals(RefKind::Call).unresolved, 1);
    assert_eq!(st.kind_totals(RefKind::Inherit).unresolved, 1);
}

#[test]
fn cfg_variants_are_one_definition() {
    let files = [
        F::new("a.rs").call("go", None, 1),
        F::new("b.rs")
            .sym("go", SymbolKind::Function, None)
            .sym("go", SymbolKind::Function, None),
    ];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    // Unique (Likely), and to the first variant.
    let want = vec![e(
        file_id("a.rs"),
        sym_id("b.rs", "go", 0),
        EdgeKind::Calls,
        Confidence::Likely,
        1,
    )];
    assert_eq!(all_edges(&out), want);
}

#[test]
fn candidate_cap() {
    let mut files: Vec<F> = (0..9)
        .map(|i| F::new(&format!("d{i}.rs")).sym("get", SymbolKind::Method, None))
        .collect();
    files.push(F::new("a.rs").call("get", None, 1));
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    assert!(all_edges(&out).is_empty());
    let t = total_stats(&out).kind_totals(RefKind::Call);
    assert_eq!((t.seen, t.capped, t.unresolved), (1, 1, 0));

    // Eight is within the cap.
    files.remove(0);
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    let edges = all_edges(&out);
    assert_eq!(edges.len(), 8);
    assert!(edges.iter().all(|e| e.confidence == Confidence::Possible));
}

#[test]
fn recursion_gives_no_edge() {
    let files = [F::new("a.rs")
        .sym("fact", SymbolKind::Function, None)
        .call("fact", Some(0), 2)];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    assert!(all_edges(&out).is_empty());
    assert_eq!(total_stats(&out).ref_totals().self_refs, 1);
}

#[test]
fn counts_equal_sites_and_best_confidence_wins() {
    let files = [
        F::new("a.rs")
            .sym("main", SymbolKind::Function, None)
            .call("work", Some(0), 2)
            .call("work", Some(0), 3)
            .call("work", Some(0), 3) // same line: one site
            .call("work", Some(0), 9),
        F::new("b.rs").sym("work", SymbolKind::Function, None),
    ];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    for f in &out {
        for e in &f.edges {
            let n = f
                .sites
                .iter()
                .filter(|s| (s.src, s.dst, s.kind) == (e.src, e.dst, e.kind))
                .count();
            assert_eq!(e.count as usize, n);
        }
        assert!(f.sites.iter().all(|s| s.file == f.file));
    }
    assert_eq!(all_edges(&out)[0].count, 3);
}

/// A toy resolver for tests: an import `m` reaches the file `m.rs` (or is
/// outside when there is none); a reference whose name was bound by an
/// import of the form `m::name` resolves to `name` in `m.rs`; `std` names
/// are outside.
struct Toy;
struct ToyPrepared<'a> {
    repo: &'a Repo<'a>,
}

impl LangResolver for Toy {
    fn lang(&self) -> &[Lang] {
        &[Lang::Rust]
    }
    fn prepare<'a>(&self, repo: &'a Repo<'a>) -> Box<dyn Prepared + 'a> {
        Box::new(ToyPrepared { repo })
    }
}

impl Prepared for ToyPrepared<'_> {
    fn resolve_imports(&self, file: &FileInput, out: &mut Bindings) {
        for i in &file.refs.imports {
            let (m, name) = i.module.split_once("::").unwrap_or((&i.module, ""));
            if m == "std" {
                out.import_outside();
                out.bind(name, atlas_resolve::core::Binding::Unknown);
                continue;
            }
            match self.repo.file_index(&path(&format!("{m}.rs"))) {
                Some(t) => {
                    out.import_file(t, i.line);
                    if !name.is_empty() {
                        let f = self.repo.file(t);
                        if let Some(si) = f.symbols.iter().position(|s| s.name == name) {
                            out.bind(
                                name,
                                atlas_resolve::core::Binding::Symbol(SymRef {
                                    file: t,
                                    sym: si as u32,
                                }),
                            );
                        }
                    }
                }
                None => out.import_unresolved(),
            }
        }
    }

    fn resolve_ref(&self, _file: &FileInput, r: &Reference, b: &Bindings) -> Resolution {
        if !r.qualifier.is_empty() {
            return Resolution::None;
        }
        match b.get(&r.name) {
            [atlas_resolve::core::Binding::Symbol(s)] => Resolution::One(Target::Symbol(*s)),
            [atlas_resolve::core::Binding::Unknown] => Resolution::Outside,
            _ => Resolution::None,
        }
    }
}

fn toy() -> Registry {
    let mut r = Registry::baseline();
    r.register(Box::new(Toy));
    r
}

#[test]
fn three_file_fixture_with_a_language_resolver() {
    // main.rs imports util::parse and store; calls parse (bound),
    // save (visible through `store`), print (std: outside), hidden
    // (defined only in other.rs, which is neither imported nor in the unit).
    let files = [
        F::new("main.rs")
            .unit(1)
            .sym("main", SymbolKind::Function, None)
            .import("util::parse", 1)
            .import("store", 2)
            .import("std::print", 3)
            .import("missing", 4)
            .call("parse", Some(0), 10)
            .call("save", Some(0), 11)
            .call("print", Some(0), 12)
            .call("hidden", Some(0), 13)
            .call("parse", None, 20),
        F::new("util.rs")
            .unit(1)
            .sym("parse", SymbolKind::Function, None)
            .sym("Config", SymbolKind::Struct, None)
            .r(RefKind::TypeUse, "", "Config", Some(0), 3),
        F::new("store.rs")
            .unit(2)
            .sym("save", SymbolKind::Function, None),
        F::new("other.rs")
            .unit(3)
            .sym("hidden", SymbolKind::Function, None),
    ];
    let r = repo(&files);
    let out = resolve_all(&r, &toy(), 1);
    let m = s("main.rs", "main");
    let mf = file_id("main.rs");
    let want = sorted(vec![
        e(
            mf,
            file_id("util.rs"),
            EdgeKind::Imports,
            Confidence::Resolved,
            1,
        ),
        e(
            mf,
            file_id("store.rs"),
            EdgeKind::Imports,
            Confidence::Resolved,
            1,
        ),
        e(
            m,
            s("util.rs", "parse"),
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        ),
        e(
            m,
            s("store.rs", "save"),
            EdgeKind::Calls,
            Confidence::Likely,
            1,
        ),
        e(
            mf,
            s("util.rs", "parse"),
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        ),
        e(
            s("util.rs", "parse"),
            s("util.rs", "Config"),
            EdgeKind::UsesType,
            Confidence::Resolved,
            1,
        ),
    ]);
    assert_eq!(sorted(all_edges(&out)), want);
    let st = total_stats(&out);
    let calls = st.kind_totals(RefKind::Call);
    assert_eq!(calls.seen, 5);
    assert_eq!(calls.outside, 1);
    assert_eq!(calls.unresolved, 1);
    let imp = st.import_totals();
    assert_eq!(
        (imp.seen, imp.edges, imp.outside, imp.unresolved),
        (4, 2, 1, 1)
    );

    // Without the resolver, `hidden` is visible repository-wide.
    let base = resolve_all(&r, &Registry::baseline(), 1);
    assert!(
        all_edges(&base)
            .iter()
            .any(|e| e.dst == s("other.rs", "hidden"))
    );
    assert!(all_edges(&base).iter().all(|e| e.kind != EdgeKind::Imports));
    assert_eq!(total_stats(&base).import_totals().unresolved, 4);
}

#[test]
fn a_resolver_for_another_language_is_not_used() {
    let files = [
        F::new("main.rs").lang(Lang::Python).import("util", 1),
        F::new("util.rs"),
    ];
    let out = resolve_all(&repo(&files), &toy(), 1);
    assert!(all_edges(&out).is_empty());
}

/// A deterministic generator: xorshift64*.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

const NAMES: [&str; 12] = [
    "get", "set", "new", "run", "parse", "load", "save", "open", "close", "Config", "Item", "Node",
];

/// `n` files with random symbols and references, some files in Python.
fn synthetic(n: usize, seed: u64) -> Vec<F> {
    let mut rng = Rng(seed);
    (0..n)
        .map(|i| {
            let mut f = F::new(&format!("m{}/f{i}.rs", i % 7)).unit((i % 3) as u64 + 1);
            if i % 5 == 0 {
                f = f.lang(Lang::Python);
            }
            let syms = rng.below(6);
            for k in 0..syms {
                let name = NAMES[rng.below(NAMES.len())];
                let kind = if name.starts_with(char::is_uppercase) {
                    SymbolKind::Struct
                } else {
                    SymbolKind::Function
                };
                let parent = if k > 0 && rng.below(3) == 0 {
                    Some(rng.below(k) as u32)
                } else {
                    None
                };
                let q = match parent {
                    Some(p) => format!("{}::{name}", f.symbols[p as usize].qualified),
                    None => name.to_owned(),
                };
                f = f.sym(&q, kind, parent);
            }
            for _ in 0..rng.below(4) {
                let t = rng.below(n);
                f = f.import(&format!("m{}/f{t}", t % 7), rng.below(5) as u32 + 1);
            }
            for _ in 0..rng.below(10) {
                let kind = [RefKind::Call, RefKind::TypeUse, RefKind::Inherit][rng.below(3)];
                let scope = if syms > 0 && rng.below(2) == 0 {
                    Some(rng.below(syms) as u32)
                } else {
                    None
                };
                let q = ["", "self", "Config", "x.y"][rng.below(4)];
                f = f.r(
                    kind,
                    q,
                    NAMES[rng.below(NAMES.len())],
                    scope,
                    rng.below(50) as u32 + 1,
                );
            }
            f
        })
        .collect()
}

#[test]
fn output_is_the_same_for_shuffled_input_and_any_thread_count() {
    for registry in [Registry::baseline(), toy()] {
        let files = synthetic(400, 7);
        let base = format!("{:?}", resolve_all(&repo(&files), &registry, 1));
        assert!(base.len() > 1000);
        let mut rng = Rng(42);
        for threads in [1, 8] {
            let mut shuffled = synthetic(400, 7);
            rng.shuffle(&mut shuffled);
            for f in &mut shuffled {
                rng.shuffle(&mut f.refs.refs);
            }
            let got = format!("{:?}", resolve_all(&repo(&shuffled), &registry, threads));
            assert_eq!(got.as_bytes(), base.as_bytes(), "threads {threads}");
        }
    }
}

#[test]
fn resolve_file_is_that_files_part_of_resolve_all() {
    let files = synthetic(300, 3);
    let r = repo(&files);
    let reg = toy();
    let all = resolve_all(&r, &reg, 4);
    let table = SymbolTable::build(&r);
    let prepared = reg.prepare(&r);
    for (i, want) in all.iter().enumerate() {
        assert_eq!(&resolve_file(&r, &table, &prepared, i as u32), want);
    }
    let empty = PreparedSet::empty();
    let base = resolve_all(&r, &Registry::baseline(), 2);
    for (i, want) in base.iter().enumerate() {
        assert_eq!(&resolve_file(&r, &table, &empty, i as u32), want);
    }
}

#[test]
fn duplicate_paths_are_refused() {
    let files = [F::new("a.rs"), F::new("a.rs")];
    assert!(Repo::new(files.iter().map(F::input).collect(), Vec::new()).is_err());
}

#[test]
fn bad_indexes_do_not_panic() {
    let mut f = F::new("a.rs").sym("x", SymbolKind::Function, Some(99));
    f = f.call("x", Some(42), 1);
    // A parent cycle.
    f = f
        .sym("y", SymbolKind::Function, Some(2))
        .sym("z", SymbolKind::Function, Some(1));
    f = f.call("q", Some(2), 2);
    let files = [f];
    let out = resolve_all(&repo(&files), &Registry::baseline(), 1);
    assert_eq!(all_edges(&out).len(), 1);
}
