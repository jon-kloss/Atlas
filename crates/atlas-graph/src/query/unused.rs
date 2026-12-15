//! Unused code (SDD 6.5, open question Q14).
//!
//! SDD 6.5 exempts entry points and things named by an adapter; both arrive
//! in M3, so the result is **provisional**. Until then these stand-ins
//! apply, and every caller prints the result as provisional.
//!
//! **Files.** A live source file (file kind `Source`, a language Atlas
//! parses) is *unused* when no
//! other file has a dependency edge into it at `Likely` or better, and
//! *possibly unused* when only `Possible` edges point at it. Exempt:
//! test, generated, vendored, minified and unparsed files; files flagged
//! `ENTRY_POINT`; files with an exported symbol (SDD 5.2 public surface; the
//! caller says which); and files by entry-point name: `lib.rs`, `main.rs`,
//! `build.rs`, anything under `src/bin/`, `examples/`, `benches/` or
//! `fuzz_targets/`, `__init__.py` and `__main__.py`.
//! Package `exports` and `main` targets need the manifests and are not read
//! here.
//!
//! **Symbols** ([`Store::unused_symbols`], SQL over `edge` and `node`). A
//! symbol is unused when no *other* node has a dependency edge into it at
//! `Likely` or better, possibly unused when only `Possible` ones do. A call
//! from a sibling in the same file counts; a self edge does not. Exempt:
//! exported and test symbols, entry points, symbols in test, generated or
//! vendored files, symbols named `main`, dunder names (`__init__`, also
//! as the last part of a qualified name, `Cls.__reduce__`), Rust trait
//! implementation members (named `<T as Trait>::m`, also under a module
//! prefix, `sinks::<T as Trait>::Error`; called through the trait), methods whose enclosing symbol is on either end of an `Inherits` edge
//! (overrides and implementations are called through the base), and
//! constants and statics of every language (a stand-in: Atlas extracts no
//! value reads, and SDD 6.1 has no edge kind for one, so a `const` or
//! `static` read as a value never gets an inbound edge; Rust first, other
//! languages by #548, held for Jon in open question 45; a function passed as a value, such as
//! `.map(f)`, has the same gap and stays a candidate), and
//! Rust symbols in files under a `benches/` folder (Cargo's benchmark targets:
//! the runner calls them, registered by `#[bench]` or by name in a macro
//! such as `criterion_group!`, the same entry-point stand-in as the file
//! rule). Same-name Rust symbols with one parent in one file (the `cfg`
//! variants of one item, which the Rust resolver treats as one definition,
//! the first) count as one: each is as used as the most used of them.
//!
//! **Framework methods** (#548 rule D, held for Jon in open question 45).
//! TypeScript and JavaScript methods named `constructor` or after a React
//! class component lifecycle method (`render`, `componentDidMount`, ...)
//! are left out: `new` and React call them by name.
//!
//! **Declaration files** (#548 rule E, held for Jon in open question 45).
//! Symbols of TypeScript declaration files (`*.d.ts`, `*.d.mts`,
//! `*.d.cts`) are left out: they
//! describe ambient globals and module shapes that type checking reads,
//! which gives no edge.
//!
//! **Nested symbols** (#548 rule B, held for Jon in open question 45). In
//! Python, TypeScript and JavaScript, a symbol inside a function or method
//! (directly or through classes) is listed only when its nearest enclosing
//! function is, at the lower of the two levels: closures a decorator
//! returns and classes a factory makes are used by the body that returns or
//! passes them, which gives no edge. Not Rust, whose resolver links uses of
//! body-local items.
//!
//! **Mentions** (bug #395). A function or method that would be unused is
//! possibly unused instead when its short name is a mention of any file
//! (`ref_name` rows under [`atlas_core::refs::mention_key`]): a name
//! written as a value outside a call (`.map(Foo::parse)`, a waker vtable
//! `[clone_waker, wake]`) or a method called on a value the resolver could
//! not type (`strategy.is_match(x)`). Mentions give no edge (SDD 6.1 has no
//! edge kind for a value use, open question 45); matching by name errs
//! toward not accusing used code. Only the Rust extractor fills mentions,
//! so the rule applies to Rust symbols only.

use std::collections::{HashMap, HashSet};

use atlas_core::refs::mention_key;
use atlas_core::{
    Confidence, EdgeKind, FileKind, Lang, NodeFlags, NodeId, NodeKind, Result, SymbolKind,
};

use crate::db_err;
use crate::memory::{Graph, Ix};
use crate::store::Store;
use crate::write::WriteTx;

/// How sure Atlas is that code is dead. The value is what the `Unused`
/// metric stores; a node with no value is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnusedLevel {
    /// Only `Possible` edges point at it.
    PossiblyUnused = 1,
    /// Nothing points at it.
    Unused = 2,
}

impl UnusedLevel {
    /// The metric value.
    pub fn value(self) -> f64 {
        f64::from(self as u8)
    }
}

/// Flags that take a file or symbol out of the question.
const EXEMPT: NodeFlags = NodeFlags(
    NodeFlags::TEST.0
        | NodeFlags::GENERATED.0
        | NodeFlags::VENDORED.0
        | NodeFlags::MINIFIED.0
        | NodeFlags::NOT_PARSED.0
        | NodeFlags::ENTRY_POINT.0,
);

/// A TypeScript or JavaScript method the runtime or a framework calls by
/// its name: `constructor` (run by `new`) and the React class component
/// lifecycle (#548 rule D, held for Jon in open question 45).
fn framework_method(lang: i64, subkind: i64, short: &str) -> bool {
    const NAMES: [&str; 16] = [
        "constructor",
        "componentWillMount",
        "componentWillReceiveProps",
        "componentWillUpdate",
        "UNSAFE_componentWillReceiveProps",
        "UNSAFE_componentWillUpdate",
        "render",
        "componentDidMount",
        "componentDidUpdate",
        "componentWillUnmount",
        "shouldComponentUpdate",
        "getSnapshotBeforeUpdate",
        "componentDidCatch",
        "getDerivedStateFromProps",
        "getDerivedStateFromError",
        "UNSAFE_componentWillMount",
    ];
    subkind == i64::from(SymbolKind::Method.value())
        && [Lang::TypeScript, Lang::Tsx, Lang::JavaScript]
            .iter()
            .any(|l| i64::from(l.value()) == lang)
        && NAMES.contains(&short)
}

/// Exempt by its name, in every language: a dunder (`__init__`, also as
/// the last part of a qualified name, `Cls.__reduce__`), and a Rust trait
/// implementation member (`<T as Trait>::m`, also under a module prefix,
/// `sinks::<T as Trait>::Error`) and the items local to one (#390: their
/// uses inside the body give no edge) (bug #548).
fn exempt_by_name(name: &str) -> bool {
    let short = name.rsplit(['.', ':']).next().unwrap_or(name);
    if short.starts_with("__") && short.ends_with("__") {
        return true;
    }
    // `<`, then ` as `, then `>::`, in that order (SQL `LIKE '%<% as %>::%'`).
    name.find('<')
        .and_then(|a| name[a..].find(" as ").map(|b| a + b + 4))
        .is_some_and(|c| name[c..].contains(">::"))
}

/// Whether the file at `path` is an entry point by its name (the M2
/// stand-in for SDD 6.5's entry points).
pub fn is_entry_path(path: &[u8]) -> bool {
    let name = path.rsplit(|&b| b == b'/').next().unwrap_or(path);
    if matches!(
        name,
        b"lib.rs" | b"main.rs" | b"build.rs" | b"__init__.py" | b"__main__.py"
    ) {
        return true;
    }
    // Cargo's own entry points: the binaries, examples, benchmarks and fuzz
    // targets are started by `cargo`, not called from other files.
    [
        &b"src/bin/"[..],
        b"examples/",
        b"benches/",
        b"fuzz_targets/",
    ]
    .iter()
    .any(|d| {
        path.starts_with(d)
            || path
                .windows(d.len() + 1)
                .any(|w| w[0] == b'/' && &w[1..] == *d)
    })
}

/// The files that look unused, by ascending index. `exported(f)` says
/// whether file `f` holds an exported symbol (exempt). Edges come from the
/// in-memory graph, which joins file ends: an edge from a symbol of file
/// `A` to file `B` is an edge `A -> B`.
pub fn unused_files(g: &Graph, exported: impl Fn(Ix) -> bool) -> Vec<(Ix, UnusedLevel)> {
    let mut out = Vec::new();
    for n in 0..g.structure_len() as Ix {
        if !g.is_live(n) || g.kind(n) != NodeKind::File {
            continue;
        }
        if g.subkind(n).file_kind(NodeKind::File) != Some(FileKind::Source)
            || g.lang(n) == Lang::Other
            || g.flags(n).bits() & EXEMPT.bits() != 0
            || is_entry_path(g.path(n))
            || exported(n)
        {
            continue;
        }
        let mut level = Some(UnusedLevel::Unused);
        for i in g.inc.row(n) {
            let src = g.inc.target[i];
            let kind = g.inc.kind[i];
            if src == n || !g.is_live(src) || !kind.is_dependency() {
                continue;
            }
            if g.inc.confidence[i] >= Confidence::Likely {
                level = None;
                break;
            }
            level = Some(UnusedLevel::PossiblyUnused);
        }
        if let Some(l) = level {
            out.push((n, l));
        }
    }
    out
}

impl Store {
    /// The files that own at least one exported symbol.
    pub fn files_with_exported_symbols(&self) -> Result<HashSet<NodeId>> {
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT DISTINCT f.hash FROM node n JOIN node f ON f.id = n.file \
                 WHERE n.kind = {} AND n.flags & {} != 0",
                NodeKind::Symbol.value(),
                NodeFlags::EXPORTED.bits()
            ))
            .map_err(db_err)?;
        let rows = st
            .query_map([], |r| r.get::<_, i64>(0).map(NodeId::from_i64))
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// The symbols that look unused (rules in the module docs), by id as
    /// signed integers.
    ///
    /// One pass over `edge` (a covering scan of its primary key) finds the
    /// best inbound confidence per node and the nodes on an `Inherits` edge;
    /// one query over `node` finds the candidates. The per-node lookups of an
    /// `edge_dst` join cost about nine times as much (#439).
    pub fn unused_symbols(&self) -> Result<Vec<(NodeId, UnusedLevel)>> {
        let likely = i64::from(Confidence::Likely.value());
        let inherits = i64::from(EdgeKind::Inherits.value());
        let mut dep = [false; 256];
        for k in EdgeKind::ALL.into_iter().filter(|k| k.is_dependency()) {
            dep[usize::from(k.value())] = true;
        }
        // One snapshot for the three reads: a write between them could leave
        // a node newer than the marks.
        let _snapshot = self.conn.unchecked_transaction().map_err(db_err)?;
        // Per node number (dense): bit 0 a Possible inbound edge, bit 1 a
        // Likely or better one, bit 2 an end of an `Inherits` edge.
        let top: i64 = self
            .conn
            .query_row("SELECT IFNULL(MAX(id), 0) FROM node", [], |r| r.get(0))
            .map_err(db_err)?;
        let mut mark = vec![0u8; usize::try_from(top).unwrap_or(0) + 1];
        {
            let mut st = self
                .conn
                .prepare("SELECT src, dst, kind, confidence FROM edge")
                .map_err(db_err)?;
            let mut rows = st.query([]).map_err(db_err)?;
            while let Some(r) = rows.next().map_err(db_err)? {
                let (src, dst, kind, conf): (i64, i64, i64, i64) = (
                    r.get(0).map_err(db_err)?,
                    r.get(1).map_err(db_err)?,
                    r.get(2).map_err(db_err)?,
                    r.get(3).map_err(db_err)?,
                );
                let len = mark.len();
                let at = |v: i64| usize::try_from(v).ok().filter(|&v| v < len);
                if kind == inherits {
                    for end in [src, dst] {
                        if let Some(i) = at(end) {
                            mark[i] |= 4;
                        }
                    }
                }
                if src != dst
                    && usize::try_from(kind).is_ok_and(|k| k < 256 && dep[k])
                    && let Some(i) = at(dst)
                {
                    mark[i] |= if conf >= likely { 2 } else { 1 };
                }
            }
        }
        let sql = format!(
            "SELECT n.id, n.hash, n.subkind, n.name, n.lang, n.parent \
             FROM node n \
             JOIN node f ON f.id = n.file \
             WHERE n.kind = {symbol} AND n.flags & {exempt} = 0 AND f.flags & {exempt_file} = 0 \
               AND NOT (n.lang = {rust} AND (f.path GLOB 'benches/*' OR f.path GLOB '*/benches/*')) \
               AND n.name NOT IN ('main') \
               AND n.subkind != {constant} AND f.path NOT GLOB '*.d.ts' \
               AND f.path NOT GLOB '*.d.mts' AND f.path NOT GLOB '*.d.cts'",
            symbol = NodeKind::Symbol.value(),
            exempt = (NodeFlags::EXPORTED.bits()
                | NodeFlags::TEST.bits()
                | NodeFlags::ENTRY_POINT.bits()),
            exempt_file = (NodeFlags::TEST.bits()
                | NodeFlags::GENERATED.bits()
                | NodeFlags::VENDORED.bits()
                | NodeFlags::MINIFIED.bits()),
            rust = Lang::Rust.value(),
            constant = u16::from(SymbolKind::Constant.value()),
        );
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    NodeId::from_i64(r.get(1)?),
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                ))
            })
            .map_err(db_err)?;
        let mut mentioned = self
            .conn
            .prepare("SELECT 1 FROM ref_name WHERE name = ?1 LIMIT 1")
            .map_err(db_err)?;
        let rust = i64::from(Lang::Rust.value());
        let method = i64::from(SymbolKind::Method.value());
        let callable = [SymbolKind::Function, SymbolKind::Method].map(|k| i64::from(k.value()));
        let mut out = Vec::new();
        for r in rows {
            let (nid, id, subkind, name, lang, parent) = r.map_err(db_err)?;
            let short = name.rsplit(['.', ':']).next().unwrap_or(&name);
            if exempt_by_name(&name) || framework_method(lang, subkind, short) {
                continue;
            }
            let at = |v: i64| usize::try_from(v).ok().and_then(|v| mark.get(v).copied());
            let m = at(nid).unwrap_or(0);
            if m & 2 != 0
                || (subkind == method && parent.is_some_and(|p| at(p).unwrap_or(0) & 4 != 0))
            {
                continue;
            }
            let mut level = if m & 1 == 0 {
                UnusedLevel::Unused
            } else {
                UnusedLevel::PossiblyUnused
            };
            if level == UnusedLevel::Unused && lang == rust && callable.contains(&subkind) {
                let short = name.rsplit("::").next().unwrap_or(&name);
                let key = mention_key(short) as i64;
                if mentioned.exists([key]).map_err(db_err)? {
                    level = UnusedLevel::PossiblyUnused;
                }
            }
            out.push((id, level));
        }
        out.sort_unstable_by_key(|(id, _)| id.as_i64());
        let out = self.merge_variants(out)?;
        self.follow_enclosing(out)
    }

    /// A Python, TypeScript or JavaScript symbol nested in a function or
    /// method (a closure returned by a decorator, a class made by a factory,
    /// a method of that class) follows its nearest enclosing function
    /// (#548 rule B, held for Jon in open question 45): it stays in
    /// `unused` only when the enclosing function does, at the lower of the
    /// two levels. Its use by the enclosing body (returned, passed, called)
    /// gives no edge.
    fn follow_enclosing(
        &self,
        unused: Vec<(NodeId, UnusedLevel)>,
    ) -> Result<Vec<(NodeId, UnusedLevel)>> {
        let sql = format!(
            "SELECT n.hash, n.lang, p.hash, p.subkind FROM node n JOIN node p ON p.id = n.parent \
             WHERE n.kind = {symbol} AND p.kind = {symbol}",
            symbol = NodeKind::Symbol.value(),
        );
        let callable = [SymbolKind::Function, SymbolKind::Method].map(|k| i64::from(k.value()));
        let langs = [Lang::Python, Lang::TypeScript, Lang::Tsx, Lang::JavaScript]
            .map(|l| i64::from(l.value()));
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        // Per symbol: its language, its parent symbol and whether that parent
        // is a function or method.
        let parent: HashMap<NodeId, (i64, NodeId, bool)> = st
            .query_map([], |r| {
                Ok((
                    NodeId::from_i64(r.get(0)?),
                    (
                        r.get::<_, i64>(1)?,
                        NodeId::from_i64(r.get(2)?),
                        callable.contains(&r.get::<_, i64>(3)?),
                    ),
                ))
            })
            .map_err(db_err)?
            .collect::<std::result::Result<_, _>>()
            .map_err(db_err)?;
        // The nearest enclosing function or method, through classes too
        // (`make.K.run` follows `make`). Python, TypeScript and JavaScript
        // only: Rust resolves uses of items local to a body (#390), so there
        // the rule would hide only dead code.
        let mut enclosing: HashMap<NodeId, NodeId> = HashMap::new();
        for (&id, &(lang, _, _)) in &parent {
            if !langs.contains(&lang) {
                continue;
            }
            let mut at = id;
            for _ in 0..64 {
                let Some(&(_, p, is_callable)) = parent.get(&at) else {
                    break;
                };
                if is_callable {
                    enclosing.insert(id, p);
                    break;
                }
                at = p;
            }
        }
        let own: HashMap<NodeId, UnusedLevel> = unused.iter().copied().collect();
        // The level after the rule, outermost enclosing function first.
        fn settle(
            id: NodeId,
            own: &HashMap<NodeId, UnusedLevel>,
            enclosing: &HashMap<NodeId, NodeId>,
            memo: &mut HashMap<NodeId, Option<UnusedLevel>>,
            depth: u32,
        ) -> Option<UnusedLevel> {
            if let Some(&l) = memo.get(&id) {
                return l;
            }
            let mine = own.get(&id).copied();
            let l = match (mine, enclosing.get(&id)) {
                (None, _) => None,
                (Some(l), None) => Some(l),
                (Some(_), Some(_)) if depth > 64 => None,
                (Some(l), Some(&p)) => {
                    settle(p, own, enclosing, memo, depth + 1).map(|pl| pl.min(l))
                }
            };
            memo.insert(id, l);
            l
        }
        let mut memo = HashMap::new();
        Ok(unused
            .iter()
            .filter_map(|&(id, _)| settle(id, &own, &enclosing, &mut memo, 0).map(|l| (id, l)))
            .collect())
    }

    /// Same-name Rust symbols with one parent in one file are one item (its
    /// `cfg` variants): drop the members of a group where one is not in
    /// `unused` (used or exempt), and give the rest the group's lowest
    /// level. The groups come from one query over the Rust symbols.
    fn merge_variants(
        &self,
        unused: Vec<(NodeId, UnusedLevel)>,
    ) -> Result<Vec<(NodeId, UnusedLevel)>> {
        let level: HashMap<NodeId, UnusedLevel> = unused.iter().copied().collect();
        let sql = format!(
            "SELECT n.hash, n.file, IFNULL(n.parent, -1), n.name FROM node n \
             JOIN (SELECT file, IFNULL(parent, -1) AS p, name FROM node \
                   WHERE kind = {symbol} AND lang = {rust} \
                   GROUP BY file, p, name HAVING COUNT(*) > 1) g \
               ON g.file = n.file AND g.p = IFNULL(n.parent, -1) AND g.name = n.name \
             WHERE n.kind = {symbol} AND n.lang = {rust}",
            symbol = NodeKind::Symbol.value(),
            rust = Lang::Rust.value(),
        );
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    NodeId::from_i64(r.get(0)?),
                    (
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                    ),
                ))
            })
            .map_err(db_err)?;
        // Per group: whether a member is used, and the lowest level.
        let mut group_of: HashMap<NodeId, usize> = HashMap::new();
        let mut groups: Vec<Option<UnusedLevel>> = Vec::new();
        let mut index: HashMap<(i64, i64, String), usize> = HashMap::new();
        for r in rows {
            let (id, key) = r.map_err(db_err)?;
            let next = groups.len();
            let g = *index.entry(key).or_insert(next);
            if g == next {
                groups.push(Some(UnusedLevel::Unused));
            }
            groups[g] = match (groups[g], level.get(&id)) {
                (Some(a), Some(&b)) => Some(a.min(b)),
                _ => None,
            };
            group_of.insert(id, g);
        }
        Ok(unused
            .into_iter()
            .filter_map(|(id, lv)| match group_of.get(&id) {
                None => Some((id, lv)),
                Some(&g) => groups[g].map(|l| (id, l)),
            })
            .collect())
    }
}

impl WriteTx<'_> {
    /// Delete every row of the metrics in `keys`, for every node.
    pub fn delete_metric_keys(&mut self, keys: &[atlas_core::MetricKey]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("DELETE FROM metric WHERE key = ?1")
            .map_err(db_err)?;
        for k in keys {
            st.execute([k.value()]).map_err(db_err)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence::*, EdgeKind::*, FileKind, Lang, NodeKind::*, RepoPath, Subkind};

    use super::*;
    use crate::query::hand::build;
    use crate::write::{EdgeRow, NodeRow};

    #[test]
    fn path_rules() {
        for p in [
            "src/lib.rs",
            "main.rs",
            "a/__init__.py",
            "x/src/bin/t.rs",
            "src/bin/t.rs",
        ] {
            assert!(is_entry_path(p.as_bytes()), "{p}");
        }
        assert!(!is_entry_path(b"src/binary.rs") && !is_entry_path(b"src/util.rs"));
        assert!(!is_entry_path(b"src/myexamples/e.rs"));
    }

    /// `hand::build` gives every node the language `Other`: make files Rust.
    fn rust(g: &mut Graph) {
        for n in 0..g.structure_len() {
            g.s.lang[n] = Lang::Rust;
        }
    }

    #[test]
    fn files_unused_possible_and_used() {
        // 0 module; 1 used (Likely from 4); 2 unused; 3 possibly (Possible
        // from 4); 4 caller (nobody calls it: unused too); 5 only a self
        // edge; 6 only a Tests edge.
        let nodes = [
            (Module, None),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
        ];
        let edges = [
            (4, 1, Calls, Likely),
            (4, 3, Calls, Possible),
            (5, 5, Calls, Exact),
            (4, 6, Tests, Exact),
        ];
        let (mut g, ix) = build(&nodes, &edges);
        rust(&mut g);
        let got: Vec<(Ix, UnusedLevel)> = unused_files(&g, |_| false);
        let want = |l: usize, lv| (ix[l], lv);
        let mut expect = vec![
            want(2, UnusedLevel::Unused),
            want(3, UnusedLevel::PossiblyUnused),
            want(4, UnusedLevel::Unused),
            want(5, UnusedLevel::Unused),
            want(6, UnusedLevel::Unused),
        ];
        expect.sort();
        assert_eq!(got, expect);
    }

    #[test]
    fn files_exemptions() {
        let nodes = [
            (Module, None),
            (File, Some(0)),
            (File, Some(0)),
            (File, Some(0)),
        ];
        let (mut g, ix) = build(&nodes, &[]);
        // 1 exported, 2 test, 3 config file; 4 a file of no known language.
        g.s.flags[ix[2] as usize] = NodeFlags::TEST;
        g.s.subkind[ix[3] as usize] = Subkind(FileKind::Config.value().into());
        let got = unused_files(&g, |f| f == ix[1]);
        assert!(got.is_empty(), "{got:?}");
    }

    fn row(id: u64, kind: atlas_core::NodeKind, sub: u16, name: &str, flags: NodeFlags) -> NodeRow {
        NodeRow {
            id: NodeId(id),
            parent: None,
            kind,
            subkind: Subkind(sub),
            name: name.into(),
            path: RepoPath::try_from("f.rs").unwrap(),
            file: if kind == Symbol {
                Some(NodeId(1))
            } else {
                None
            },
            start_line: 1,
            end_line: 1,
            lang: Lang::Other,
            flags,
            content_hash: None,
        }
    }

    fn edge(src: u64, dst: u64, kind: EdgeKind, confidence: Confidence) -> EdgeRow {
        EdgeRow {
            src: NodeId(src),
            dst: NodeId(dst),
            kind,
            confidence,
            count: 1,
        }
    }

    impl Store {
        /// The SQL-join version this module used before #439, kept to compare against.
        fn unused_symbols_reference(&self) -> Result<Vec<(NodeId, UnusedLevel)>> {
            let dep: Vec<String> = EdgeKind::ALL
                .into_iter()
                .filter(|k| k.is_dependency())
                .map(|k| k.value().to_string())
                .collect();
            let sql = format!(
                "SELECT n.hash, n.subkind, n.name, n.lang, MAX(CASE WHEN e.src IS NULL THEN 0 \
                                  WHEN e.confidence >= {likely} THEN 2 ELSE 1 END) AS best \
             FROM node n \
             JOIN node f ON f.id = n.file \
             LEFT JOIN edge e ON e.dst = n.id AND e.src != n.id AND e.kind IN ({kinds}) \
             WHERE n.kind = {symbol} AND n.flags & {exempt} = 0 AND f.flags & {exempt_file} = 0 \
               AND NOT (n.lang = {rust} AND (f.path GLOB 'benches/*' OR f.path GLOB '*/benches/*')) \
               AND n.name NOT IN ('main') \
               AND n.subkind != {constant} AND f.path NOT GLOB '*.d.ts' \
               AND f.path NOT GLOB '*.d.mts' AND f.path NOT GLOB '*.d.cts' \
               AND NOT (n.subkind = {method} AND EXISTS ( \
                    SELECT 1 FROM edge i WHERE i.kind = {inherits} \
                      AND (i.src = n.parent OR i.dst = n.parent))) \
             GROUP BY n.id HAVING best < 2",
                likely = Confidence::Likely.value(),
                kinds = dep.join(","),
                symbol = NodeKind::Symbol.value(),
                exempt = (NodeFlags::EXPORTED.bits()
                    | NodeFlags::TEST.bits()
                    | NodeFlags::ENTRY_POINT.bits()),
                exempt_file = (NodeFlags::TEST.bits()
                    | NodeFlags::GENERATED.bits()
                    | NodeFlags::VENDORED.bits()
                    | NodeFlags::MINIFIED.bits()),
                method = u16::from(SymbolKind::Method.value()),
                inherits = EdgeKind::Inherits.value(),
                rust = Lang::Rust.value(),
                constant = u16::from(SymbolKind::Constant.value()),
            );
            let mut st = self.conn.prepare(&sql).map_err(db_err)?;
            let rows = st
                .query_map([], |r| {
                    Ok((
                        NodeId::from_i64(r.get(0)?),
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .map_err(db_err)?;
            let mut mentioned = self
                .conn
                .prepare("SELECT 1 FROM ref_name WHERE name = ?1 LIMIT 1")
                .map_err(db_err)?;
            let rust = i64::from(Lang::Rust.value());
            let callable = [SymbolKind::Function, SymbolKind::Method].map(|k| i64::from(k.value()));
            let mut out = Vec::new();
            for r in rows {
                let (id, subkind, name, lang, best) = r.map_err(db_err)?;
                let short = name.rsplit(['.', ':']).next().unwrap_or(&name);
                if exempt_by_name(&name) || framework_method(lang, subkind, short) {
                    continue;
                }
                let mut level = if best == 0 {
                    UnusedLevel::Unused
                } else {
                    UnusedLevel::PossiblyUnused
                };
                if level == UnusedLevel::Unused && lang == rust && callable.contains(&subkind) {
                    let short = name.rsplit("::").next().unwrap_or(&name);
                    let key = mention_key(short) as i64;
                    if mentioned.exists([key]).map_err(db_err)? {
                        level = UnusedLevel::PossiblyUnused;
                    }
                }
                out.push((id, level));
            }
            out.sort_unstable_by_key(|(id, _)| id.as_i64());
            let out = self.merge_variants(out)?;
            self.follow_enclosing(out)
        }
    }

    #[test]
    fn symbol_rules() {
        let f = SymbolKind::Function.value() as u16;
        let m = SymbolKind::Method.value() as u16;
        let c = SymbolKind::Class.value() as u16;
        let none = NodeFlags::EMPTY;
        let mut store = Store::in_memory().unwrap();
        let file = row(1, File, 0, "f.rs", none);
        let mut nodes = vec![file];
        // 10 private, no callers: unused. 11 only Possible callers.
        // 12 called Likely. 13 exported. 14 test. 15 `main`. 16 `__init__`.
        // 17 only a self edge. 18 called by a sibling in the same file
        // through a Resolved edge. 19 caller of 18 (unused).
        for (id, name, fl) in [
            (10, "a", none),
            (11, "b", none),
            (12, "c", none),
            (13, "d", NodeFlags::EXPORTED),
            (14, "e", NodeFlags::TEST),
            (15, "main", none),
            (16, "__init__", none),
            (17, "g", none),
            (18, "h", none),
            (19, "i", none),
        ] {
            nodes.push(row(id, Symbol, f, name, fl));
        }
        // 20 class with an Inherits edge; 21 its method (exempt); 22 a class
        // without one; 23 its method (unused); 24 inherits' target class.
        nodes.push(row(20, Symbol, c, "K", NodeFlags::EXPORTED));
        let mut m21 = row(21, Symbol, m, "K::run", none);
        m21.parent = Some(NodeId(20));
        nodes.push(m21);
        nodes.push(row(22, Symbol, c, "L", NodeFlags::EXPORTED));
        let mut m23 = row(23, Symbol, m, "L::run", none);
        m23.parent = Some(NodeId(22));
        nodes.push(m23);
        nodes.push(row(24, Symbol, c, "Base", NodeFlags::EXPORTED));
        // 25 a Rust trait implementation method, called through the trait.
        nodes.push(row(25, Symbol, m, "<K as Base>::run", none));
        // A symbol in a test file is exempt.
        nodes.push(row(2, File, 1, "t.rs", NodeFlags::TEST));
        let mut s30 = row(30, Symbol, f, "in_test_file", none);
        s30.file = Some(NodeId(2));
        nodes.push(s30);
        // `cfg` variants: 40 is called and 41 is not (both used); 42 and 43
        // are not called (both unused); 44 shares 43's name under another
        // parent and is called (no help to 43); 45 is a variant of 46 that
        // only a Possible edge reaches (both possibly unused). Only Rust
        // symbols merge: 47 and 48 are a non-Rust pair, 47 called.
        for (id, name) in [
            (40, "v"),
            (41, "v"),
            (42, "w"),
            (43, "w"),
            (45, "x"),
            (46, "x"),
        ] {
            let mut r = row(id, Symbol, f, name, none);
            r.lang = Lang::Rust;
            nodes.push(r);
        }
        nodes.push(row(47, Symbol, f, "y", none));
        nodes.push(row(48, Symbol, f, "y", none));
        let mut s44 = row(44, Symbol, f, "w", none);
        s44.parent = Some(NodeId(22));
        s44.lang = Lang::Rust;
        nodes.push(s44);
        // A Rust function in a benchmark file is an entry point; one in
        // another language, or under `Benches/`, is not.
        let mut bench = row(3, File, 0, "b.rs", none);
        bench.path = RepoPath::try_from("crates/x/benches/b.rs").unwrap();
        nodes.push(bench);
        let mut s50 = row(50, Symbol, f, "bench_walk", none);
        s50.file = Some(NodeId(3));
        s50.lang = Lang::Rust;
        nodes.push(s50);
        let mut s51 = row(51, Symbol, f, "helper", none);
        s51.file = Some(NodeId(3));
        nodes.push(s51);
        let mut cased = row(4, File, 0, "c.rs", none);
        cased.path = RepoPath::try_from("x/Benches/c.rs").unwrap();
        nodes.push(cased);
        let mut s52 = row(52, Symbol, f, "in_cased", none);
        s52.file = Some(NodeId(4));
        s52.lang = Lang::Rust;
        nodes.push(s52);
        // A constant or static is left out (no value reads are extracted),
        // in Rust and, since #548, in every language.
        let k = SymbolKind::Constant.value() as u16;
        let mut s60 = row(60, Symbol, k, "LIMIT", none);
        s60.lang = Lang::Rust;
        nodes.push(s60);
        nodes.push(row(61, Symbol, k, "OTHER", none));
        // Mentions (bug #395): a function passed as a value somewhere (70)
        // and a method called on an untyped value (71) are possibly unused;
        // a function with a Possible caller stays so (72); a class (73), a
        // function only named by a reference (74) and one whose name is
        // only a mention's prefix (75) stay unused.
        let mut s71 = row(71, Symbol, m, "Strat::is_match", none);
        s71.parent = Some(NodeId(22));
        for mut r in [
            row(70, Symbol, f, "from_parse", none),
            s71,
            row(72, Symbol, f, "maybe", none),
            row(73, Symbol, c, "Passed", none),
            row(74, Symbol, f, "named", none),
            row(75, Symbol, f, "is_ma", none),
        ] {
            r.lang = Lang::Rust;
            nodes.push(r);
        }
        // Only Rust fills mentions: a function of another language with a
        // mentioned name stays unused (76).
        nodes.push(row(76, Symbol, f, "from_parse", none));
        // Bug #548: a qualified dunder (80) and a trait implementation member
        // under a module prefix (81) are exempt; a name that only starts
        // with two underscores (82) is not.
        let mut s80 = row(80, Symbol, m, "Cls.__reduce__", none);
        s80.lang = Lang::Python;
        nodes.push(s80);
        let mut s81 = row(
            81,
            Symbol,
            SymbolKind::Type.value() as u16,
            "sinks::<K as Base>::Error",
            none,
        );
        s81.lang = Lang::Rust;
        nodes.push(s81);
        let mut s82 = row(82, Symbol, f, "__D", none);
        s82.lang = Lang::Python;
        nodes.push(s82);
        // An item local to a trait implementation method is exempt with it
        // (83).
        let mut s83 = row(83, Symbol, f, "sinks::<K as Base>::run::helper", none);
        s83.lang = Lang::Rust;
        nodes.push(s83);
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        store
            .write(|w| {
                let mut keys: Vec<u64> = ["from_parse", "is_match", "maybe", "Passed"]
                    .map(mention_key)
                    .to_vec();
                keys.push(atlas_core::refs::name_key("named"));
                w.insert_ref_names(NodeId(1), &keys)
            })
            .unwrap();
        store
            .write(|w| {
                w.upsert_edges(&[
                    edge(1, 11, Calls, Possible),
                    edge(1, 12, Calls, Likely),
                    edge(17, 17, Calls, Exact),
                    edge(19, 18, Calls, Resolved),
                    edge(20, 24, Inherits, Resolved),
                    edge(1, 10, Tests, Exact),
                    edge(1, 40, Calls, Resolved),
                    edge(1, 44, Calls, Resolved),
                    edge(1, 46, Calls, Possible),
                    edge(1, 47, Calls, Resolved),
                    edge(1, 72, Calls, Possible),
                ])
            })
            .unwrap();
        let got: Vec<(u64, UnusedLevel)> = store
            .unused_symbols()
            .unwrap()
            .into_iter()
            .map(|(i, l)| (i.0, l))
            .collect();
        let mut want = vec![
            (10, UnusedLevel::Unused),
            (11, UnusedLevel::PossiblyUnused),
            (17, UnusedLevel::Unused),
            (19, UnusedLevel::Unused),
            (23, UnusedLevel::Unused),
            (42, UnusedLevel::Unused),
            (43, UnusedLevel::Unused),
            (45, UnusedLevel::PossiblyUnused),
            (46, UnusedLevel::PossiblyUnused),
            (48, UnusedLevel::Unused),
            (51, UnusedLevel::Unused),
            (52, UnusedLevel::Unused),
            (70, UnusedLevel::PossiblyUnused),
            (71, UnusedLevel::PossiblyUnused),
            (72, UnusedLevel::PossiblyUnused),
            (73, UnusedLevel::Unused),
            (74, UnusedLevel::Unused),
            (75, UnusedLevel::Unused),
            (76, UnusedLevel::Unused),
            (82, UnusedLevel::Unused),
        ];
        want.sort_by_key(|(i, _)| NodeId(*i).as_i64());
        assert_eq!(got, want);
        assert_eq!(
            store.unused_symbols_reference().unwrap(),
            store.unused_symbols().unwrap()
        );
    }

    /// #548 rule D: `constructor` and React lifecycle methods in TypeScript
    /// and JavaScript are left out; other methods, a function with such a
    /// name and a Python method with such a name are not.
    #[test]
    fn framework_methods_are_left_out() {
        let f = SymbolKind::Function.value() as u16;
        let m = SymbolKind::Method.value() as u16;
        let none = NodeFlags::EMPTY;
        let mut store = Store::in_memory().unwrap();
        let mut nodes = vec![row(1, File, 0, "a.tsx", none)];
        for (id, sub, name, lang) in [
            (10, m, "App.componentDidUpdate", Lang::Tsx),
            (11, m, "Err.constructor", Lang::TypeScript),
            (12, m, "View.render", Lang::JavaScript),
            (13, m, "App.onClick", Lang::Tsx),
            (16, m, "Old.componentWillReceiveProps", Lang::JavaScript),
            (14, f, "render", Lang::TypeScript),
            (15, m, "Node.render", Lang::Python),
        ] {
            let mut r = row(id, Symbol, sub, name, none);
            r.lang = lang;
            nodes.push(r);
        }
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        let got: Vec<u64> = store
            .unused_symbols()
            .unwrap()
            .into_iter()
            .map(|(i, _)| i.0)
            .collect();
        assert_eq!(got, [13, 14, 15]);
        assert_eq!(
            store.unused_symbols_reference().unwrap(),
            store.unused_symbols().unwrap()
        );
    }

    /// #548 rule E: symbols of a `.d.ts` file are left out.
    #[test]
    fn declaration_files_are_left_out() {
        let none = NodeFlags::EMPTY;
        let i = SymbolKind::Interface.value() as u16;
        let mut store = Store::in_memory().unwrap();
        let mut d = row(1, File, 0, "g.d.ts", none);
        d.path = RepoPath::try_from("src/global.d.ts").unwrap();
        let mut dm = row(3, File, 0, "m.d.mts", none);
        dm.path = RepoPath::try_from("src/m.d.mts").unwrap();
        let mut s12 = row(12, Symbol, i, "Mod", none);
        s12.lang = Lang::TypeScript;
        s12.file = Some(NodeId(3));
        let mut t = row(2, File, 0, "a.ts", none);
        t.path = RepoPath::try_from("src/a.ts").unwrap();
        let mut s10 = row(10, Symbol, i, "Window", none);
        s10.lang = Lang::TypeScript;
        let mut s11 = row(11, Symbol, i, "Props", none);
        s11.lang = Lang::TypeScript;
        s11.file = Some(NodeId(2));
        store
            .write(|w| w.upsert_nodes(&[d, t, dm, s10, s11, s12]))
            .unwrap();
        let got: Vec<u64> = store
            .unused_symbols()
            .unwrap()
            .into_iter()
            .map(|(i, _)| i.0)
            .collect();
        assert_eq!(got, [11]);
        assert_eq!(
            store.unused_symbols_reference().unwrap(),
            store.unused_symbols().unwrap()
        );
    }

    /// #548 rule B: a symbol nested in a function follows it.
    #[test]
    fn nested_symbols_follow_their_enclosing_function() {
        let f = SymbolKind::Function.value() as u16;
        let m = SymbolKind::Method.value() as u16;
        let c = SymbolKind::Class.value() as u16;
        let none = NodeFlags::EMPTY;
        let mut store = Store::in_memory().unwrap();
        let mut nodes = vec![row(1, File, 0, "f.py", none)];
        // (id, parent, kind, name, flags): 10 called, its inner 11 is not
        // listed; 12 unused, 13 in it and 14 in 13 are; 15 only Possible
        // callers, its inner 16 becomes possibly unused; 17 exported, its
        // inner 18 is not listed; 19 a class, its uncalled method 20 is.
        for (id, parent, sub, name, fl) in [
            (10, None, f, "used", none),
            (11, Some(10), f, "used.inner", none),
            (12, None, f, "dead", none),
            (13, Some(12), f, "dead.inner", none),
            (14, Some(13), c, "dead.inner.K", none),
            (15, None, f, "maybe", none),
            (16, Some(15), f, "maybe.inner", none),
            (17, None, f, "public", NodeFlags::EXPORTED),
            (18, Some(17), f, "public.inner", none),
            (19, None, c, "C", NodeFlags::EXPORTED),
            (20, Some(19), m, "C.run", none),
            (21, Some(10), c, "used.K", none),
            (22, Some(21), m, "used.K.run", none),
        ] {
            let mut r = row(id, Symbol, sub, name, fl);
            r.parent = parent.map(NodeId);
            r.lang = Lang::Python;
            nodes.push(r);
        }
        // Rust: a dead item local to a used function stays listed (23 in
        // 24); its uses in the body get edges (#390).
        let mut s24 = row(24, Symbol, f, "rs_used", none);
        s24.lang = Lang::Rust;
        let mut s23 = row(23, Symbol, f, "rs_used::dead", none);
        s23.lang = Lang::Rust;
        s23.parent = Some(NodeId(24));
        nodes.extend([s24, s23]);
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        store
            .write(|w| {
                w.upsert_edges(&[
                    edge(1, 10, Calls, Likely),
                    edge(1, 15, Calls, Possible),
                    edge(1, 24, Calls, Likely),
                ])
            })
            .unwrap();
        let got: Vec<(u64, UnusedLevel)> = store
            .unused_symbols()
            .unwrap()
            .into_iter()
            .map(|(i, l)| (i.0, l))
            .collect();
        let mut want = vec![
            (12, UnusedLevel::Unused),
            (13, UnusedLevel::Unused),
            (14, UnusedLevel::Unused),
            (15, UnusedLevel::PossiblyUnused),
            (16, UnusedLevel::PossiblyUnused),
            (20, UnusedLevel::Unused),
            (23, UnusedLevel::Unused),
        ];
        want.sort_by_key(|(i, _)| NodeId(*i).as_i64());
        assert_eq!(got, want);
        assert_eq!(
            store.unused_symbols_reference().unwrap(),
            store.unused_symbols().unwrap()
        );
    }

    /// A seeded store: `files` files of `per` symbols of mixed kinds, flags
    /// and languages, with `edges` random edges of every kind and confidence.
    fn random_store(files: u64, per: u64, edges: u64, seed: u64) -> Store {
        let mut x = seed;
        let mut rnd = move |m: u64| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) % m
        };
        let kinds = [
            SymbolKind::Function,
            SymbolKind::Method,
            SymbolKind::Class,
            SymbolKind::Constant,
        ];
        let flags = [
            NodeFlags::EMPTY,
            NodeFlags::EMPTY,
            NodeFlags::EMPTY,
            NodeFlags::EXPORTED,
            NodeFlags::TEST,
        ];
        let mut nodes = Vec::new();
        for f in 0..files {
            let mut r = row(1 + f, File, 0, "f.rs", NodeFlags::EMPTY);
            if rnd(10) == 0 {
                r.flags = NodeFlags::GENERATED;
            }
            r.path = RepoPath::try_from(
                if rnd(8) == 0 {
                    format!("crates/c/benches/f{f}.rs")
                } else {
                    format!("src/f{f}.rs")
                }
                .as_str(),
            )
            .unwrap();
            nodes.push(r);
        }
        let base = 1_000_000;
        for i in 0..files * per {
            let mut r = row(
                base + i,
                Symbol,
                kinds[rnd(4) as usize].value() as u16,
                ["a", "b", "main", "__x__", "<T as Tr>::m", "S::run", "v"][rnd(7) as usize],
                flags[rnd(5) as usize],
            );
            r.file = Some(NodeId(1 + i / per));
            if rnd(3) > 0 {
                r.lang = Lang::Rust;
            }
            if rnd(4) == 0 && i > 0 {
                r.parent = Some(NodeId(base + rnd(i)));
            }
            nodes.push(r);
        }
        let all = [Imports, Calls, UsesType, Inherits, Tests, ChangesWith];
        let confs = [Possible, Likely, Resolved, Exact];
        let es: Vec<EdgeRow> = (0..edges)
            .map(|_| {
                edge(
                    base + rnd(files * per),
                    base + rnd(files * per),
                    all[rnd(6) as usize],
                    confs[rnd(4) as usize],
                )
            })
            .collect();
        let mut store = Store::in_memory().unwrap();
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        store.write(|w| w.upsert_edges(&es)).unwrap();
        store
            .write(|w| w.insert_ref_names(NodeId(1), &[mention_key("a"), mention_key("run")]))
            .unwrap();
        store
    }

    #[test]
    fn matches_the_sql_version_on_random_stores() {
        for seed in 1..=8 {
            let s = random_store(20, 30, 150 + seed * 40, seed);
            let (old, new) = (
                s.unused_symbols_reference().unwrap(),
                s.unused_symbols().unwrap(),
            );
            assert!(!old.is_empty(), "seed {seed}");
            assert_eq!(old, new, "seed {seed}");
        }
    }

    /// The app's timing store (`measure_queries_on_a_synthetic_store`, #423):
    /// the synthetic graph with one symbol per file, symbol edges mirroring
    /// the file edges, in a file on disk. Run:
    /// `cargo test --release -p atlas-graph --lib time_unused -- --ignored --nocapture`
    /// (`ATLAS_UNUSED_FILES` sets the size, default 100,000).
    #[test]
    #[ignore = "timing"]
    fn time_unused_symbols() {
        use crate::memory::Ix;
        let files: u32 = std::env::var("ATLAS_UNUSED_FILES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100_000);
        let g = crate::synth::synth_graph(files, 7);
        let sid = |id: NodeId| id.0 ^ 0x5a5a_5a5a_0000_0001;
        let (mut nodes, mut edges) = (Vec::new(), Vec::new());
        for n in 0..g.structure_len() as Ix {
            let id = g.id(n);
            let mut r = row(id.0, g.kind(n), 0, g.name(n), NodeFlags::EMPTY);
            r.path = RepoPath::try_from(String::from_utf8_lossy(g.path(n)).as_ref()).unwrap();
            r.parent = g.parent(n).map(|p| g.id(p));
            r.flags = g.flags(n);
            r.lang = Lang::Rust;
            if g.kind(n) == File {
                r.subkind = Subkind::from(FileKind::Source);
                r.file = Some(id);
                let f = u16::from(SymbolKind::Function.value());
                let mut s = row(sid(id), Symbol, f, "f", NodeFlags::EMPTY);
                s.parent = Some(id);
                s.file = Some(id);
                s.lang = Lang::Rust;
                nodes.push(s);
                for i in g.out.row(n) {
                    let dst = g.id(g.out.target[i]);
                    edges.push(edge(sid(id), sid(dst), g.out.kind[i], g.out.confidence[i]));
                }
            }
            nodes.push(r);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.sqlite");
        let mut store = Store::create(&path).unwrap();
        store.write(|w| w.upsert_nodes(&nodes)).unwrap();
        store.write(|w| w.upsert_edges(&edges)).unwrap();
        drop(store);
        let s = Store::open_read_only(&path).unwrap();
        println!("{} nodes, {} edges", nodes.len(), edges.len());
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let old = s.unused_symbols_reference().unwrap();
            let a = t.elapsed();
            let t = std::time::Instant::now();
            let new = s.unused_symbols().unwrap();
            println!("sql {a:?}, now {:?}, {} symbols", t.elapsed(), new.len());
            assert_eq!(old, new);
        }
    }
}
