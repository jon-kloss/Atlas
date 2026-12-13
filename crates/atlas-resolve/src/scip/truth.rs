//! Ground-truth edges from a SCIP index (open question Q6, default (a)).
//!
//! SCIP records occurrences, not edges, and has no call or import role (the
//! Import role is never set by the indexers measured in #307). The rules
//! below turn occurrences into edges at Atlas's grain (Q10): imports file to
//! file, calls from the enclosing symbol (or the file) to the target symbol.
//! Each rule is a separate function so the definition can change when Q6 is
//! ruled on.

use std::collections::{BTreeMap, HashMap};

use atlas_core::NodeId;

use super::map::{AtlasFile, AtlasRepo, LangGroup, ScipMap, Target, is_module};
use super::read::{Occ, ScipIndex};

/// Where a truth edge was seen: file index and 1-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub file: u32,
    pub line: u32,
}

/// Ground truth of one language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupTruth {
    /// (source, target) to the first site.
    pub calls: BTreeMap<(NodeId, NodeId), Site>,
    /// (source file, target file) to the first site.
    pub imports: BTreeMap<(NodeId, NodeId), Site>,
    /// Reference occurrences to in-repository function or method symbols
    /// with no Atlas node (constructors, macro-generated, cfg-hidden).
    pub calls_not_comparable: u64,
    /// Import truth needs import lines; false when the language has none
    /// in Atlas yet (no import is then scored, and import references are not
    /// kept out of call truth).
    pub imports_available: bool,
}

/// What a reference to a symbol is for call truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallTarget {
    /// An Atlas function or method: (file index, symbol index).
    Callable(u32, u32),
    /// Something that is not called: a type, a field, a module.
    NotCallable,
    /// A function or method of this repository with no Atlas node.
    NotComparable,
    External,
}

/// Classifies a reference's target for call truth: an Atlas function or
/// method node, or a SCIP method symbol with no node (not comparable).
pub fn call_target(index: &ScipIndex, map: &ScipMap, repo: &AtlasRepo, occ: &Occ) -> CallTarget {
    match map.target_of(occ.sym) {
        Target::External => CallTarget::External,
        Target::Unmapped if index.sym(occ.sym).suffix == super::Suffix::Method => {
            CallTarget::NotComparable
        }
        Target::Unmapped | Target::File(_) => CallTarget::NotCallable,
        Target::Symbol { file, sym } => {
            if repo.files[file as usize].symbols[sym as usize].is_callable() {
                CallTarget::Callable(file, sym)
            } else {
                CallTarget::NotCallable
            }
        }
    }
}

/// The node a reference on `line` of `file` comes from: the innermost
/// symbol containing it, else the file.
pub fn source_node(file: &AtlasFile, line: u32) -> NodeId {
    match file.innermost(line, |_| true) {
        Some(i) => file.symbols[i].id,
        None => file.id,
    }
}

/// Import statement spans from the lines Atlas recorded (1-based, the first
/// line of each statement) and the file text: a statement goes on while a
/// bracket opened in it is not closed, or while a line ends with `\`. So
/// `use a::{\n b,\n};`, `import {\n a\n} from "m"` and
/// `from m import (\n a)` cover all their lines. Brackets inside strings
/// or comments are counted too; import statements rarely have them.
pub fn import_spans(text: &[u8], lines: &[u32]) -> Vec<(u32, u32)> {
    let all: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
    let mut starts: Vec<u32> = lines.iter().copied().filter(|&l| l >= 1).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut out = Vec::with_capacity(starts.len());
    for start in starts {
        let mut depth: i64 = 0;
        let mut end = start;
        let mut l = start;
        while let Some(line) = all.get(l as usize - 1) {
            for &b in line.iter() {
                match b {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    _ => {}
                }
            }
            end = l;
            let cont = line.trim_ascii_end().ends_with(b"\\");
            if depth <= 0 && !cont {
                break;
            }
            l += 1;
        }
        out.push((start, end));
    }
    out
}

/// Index of the import statement containing `line`.
pub fn statement_of(spans: &[(u32, u32)], line: u32) -> Option<usize> {
    let i = spans.partition_point(|s| s.0 <= line);
    (0..i).rev().find(|&j| spans[j].1 >= line)
}

/// The file an import-line reference to `occ` imports, if any: the file the
/// symbol is defined in. For a module symbol only the last module named by
/// the statement counts (`use crate::shape::X` imports `shape`, not the
/// crate root), so `last_module` says whether `occ` is that one.
pub fn import_target(
    map: &ScipMap,
    index: &ScipIndex,
    occ: &Occ,
    last_module: bool,
) -> Option<u32> {
    if is_module(index.sym(occ.sym)) && !last_module {
        return None;
    }
    let doc = map.def_doc[occ.sym as usize]?;
    map.doc_file[doc as usize]
}

/// Derives the ground truth of every language, or of `only`.
pub fn derive(
    index: &ScipIndex,
    map: &ScipMap,
    repo: &AtlasRepo,
    only: Option<LangGroup>,
) -> BTreeMap<LangGroup, GroupTruth> {
    let mut out: BTreeMap<LangGroup, GroupTruth> = BTreeMap::new();
    for (di, d) in index.docs.iter().enumerate() {
        let Some(fi) = map.doc_file[di] else { continue };
        let file = &repo.files[fi as usize];
        let Some(g) = file.group() else { continue };
        if only.is_some_and(|o| o != g) {
            continue;
        }
        let t = out.entry(g).or_default();
        let spans = file.import_spans.as_deref();
        t.imports_available |= spans.is_some();
        // The last module occurrence of each import statement.
        let mut last_module: HashMap<usize, usize> = HashMap::new();
        if let Some(spans) = spans {
            for (oi, o) in d.occs.iter().enumerate() {
                if !o.definition
                    && is_module(index.sym(o.sym))
                    && let Some(s) = statement_of(spans, o.line)
                {
                    last_module.insert(s, oi);
                }
            }
        }
        for (oi, o) in d.occs.iter().enumerate() {
            if o.definition {
                continue;
            }
            let site = Site {
                file: fi,
                line: o.line,
            };
            let stmt = spans.and_then(|s| statement_of(s, o.line));
            if let Some(s) = stmt {
                let last = last_module.get(&s) == Some(&oi);
                if let Some(b) = import_target(map, index, o, last)
                    && b != fi
                {
                    let key = (file.id, repo.files[b as usize].id);
                    t.imports.entry(key).or_insert(site);
                }
                continue;
            }
            match call_target(index, map, repo, o) {
                CallTarget::Callable(tf, ts) => {
                    let dst = repo.files[tf as usize].symbols[ts as usize].id;
                    let src = source_node(file, o.line);
                    if src != dst {
                        t.calls.entry((src, dst)).or_insert(site);
                    }
                }
                CallTarget::NotComparable => t.calls_not_comparable += 1,
                CallTarget::NotCallable | CallTarget::External => {}
            }
        }
    }
    out
}

/// Result of checking SCIP definitions against the file text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NameCheck {
    pub checked: u64,
    pub matched: u64,
}

impl NameCheck {
    pub fn rate(&self) -> Option<f64> {
        (self.checked > 0).then(|| self.matched as f64 / self.checked as f64)
    }
}

fn plain_name(n: &str) -> bool {
    !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// Checks that the index was made from these files: for each definition of
/// a named, non-module symbol, the definition's line of the file on disk
/// must contain the name. An index of another commit fails this on every
/// shifted line. `text` gives the file text of a document index.
pub fn check_names<'a>(index: &ScipIndex, text: impl Fn(usize) -> Option<&'a [u8]>) -> NameCheck {
    let mut c = NameCheck::default();
    for (di, d) in index.docs.iter().enumerate() {
        let Some(t) = text(di) else { continue };
        let lines: Vec<&[u8]> = t.split(|&b| b == b'\n').collect();
        for o in d.occs.iter().filter(|o| o.definition) {
            let s = index.sym(o.sym);
            if is_module(s) || !plain_name(&s.name) {
                continue;
            }
            c.checked += 1;
            let ok = lines
                .get(o.line as usize - 1)
                .is_some_and(|l| l.windows(s.name.len()).any(|w| w == s.name.as_bytes()));
            c.matched += u64::from(ok);
        }
    }
    c
}
