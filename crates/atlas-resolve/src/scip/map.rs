//! Mapping SCIP documents to Atlas files and SCIP symbols to Atlas nodes.

use std::collections::{BTreeMap, HashMap};

use atlas_core::{Lang, NodeId, SymbolKind};

use super::read::{ScipIndex, Suffix, SymId, SymInfo};

/// The languages the accuracy targets are reported for. TypeScript covers
/// `.ts`, `.tsx` and JavaScript (one indexer covers them all).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LangGroup {
    Python,
    Rust,
    TypeScript,
}

impl LangGroup {
    pub const ALL: [LangGroup; 3] = [LangGroup::Python, LangGroup::Rust, LangGroup::TypeScript];

    pub fn of(lang: Lang) -> Option<LangGroup> {
        match lang {
            Lang::Rust => Some(LangGroup::Rust),
            Lang::Python => Some(LangGroup::Python),
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => Some(LangGroup::TypeScript),
            _ => None,
        }
    }

    /// The group of a path, by its extension.
    pub fn of_path(path: &str) -> Option<LangGroup> {
        Self::of(Lang::from_path(std::path::Path::new(path)))
    }

    pub fn label(self) -> &'static str {
        match self {
            LangGroup::Python => "python",
            LangGroup::Rust => "rust",
            LangGroup::TypeScript => "typescript",
        }
    }

    pub fn parse(s: &str) -> Option<LangGroup> {
        Self::ALL.into_iter().find(|g| g.label() == s)
    }
}

/// One Atlas symbol as the harness needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtlasSymbol {
    pub id: NodeId,
    /// Short name, as stored in `node.name`.
    pub name: String,
    pub kind: Option<SymbolKind>,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
}

impl AtlasSymbol {
    /// A function or method: a call target.
    pub fn is_callable(&self) -> bool {
        matches!(self.kind, Some(SymbolKind::Function | SymbolKind::Method))
    }
}

/// One Atlas file with its symbols and import statements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtlasFile {
    pub id: NodeId,
    /// Path relative to the repository root, `/`-separated.
    pub path: String,
    pub lang: Lang,
    pub symbols: Vec<AtlasSymbol>,
    /// Import statements as 1-based inclusive line spans, ordered; `None`
    /// when import lines are not known for this file's language.
    pub import_spans: Option<Vec<(u32, u32)>>,
    /// Left out of the comparison (unreadable, or its parse failed, so its
    /// import lines are unknown): no truth from it, its edges not comparable.
    pub skip: bool,
}

impl AtlasFile {
    /// Index of the innermost symbol whose lines contain `line` and that
    /// passes `keep`: the shortest span, then the later start, then the
    /// lower index.
    pub fn innermost(&self, line: u32, keep: impl Fn(&AtlasSymbol) -> bool) -> Option<usize> {
        let mut best: Option<(u32, std::cmp::Reverse<u32>, usize)> = None;
        for (i, s) in self.symbols.iter().enumerate() {
            if s.start_line <= line && line <= s.end_line && keep(s) {
                let key = (
                    s.end_line - s.start_line,
                    std::cmp::Reverse(s.start_line),
                    i,
                );
                if best.is_none_or(|b| key < b) {
                    best = Some(key);
                }
            }
        }
        best.map(|b| b.2)
    }

    pub fn group(&self) -> Option<LangGroup> {
        LangGroup::of(self.lang)
    }
}

/// The Atlas side: every file the store holds, ordered by path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtlasRepo {
    pub files: Vec<AtlasFile>,
}

/// Where a SCIP symbol lands in Atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Defined outside this index: another package, the standard library.
    External,
    /// Defined in this index but no Atlas node fits (fields, parameters,
    /// constructors, macro-generated items, files Atlas does not hold).
    Unmapped,
    /// A module or file symbol: the file it is defined in.
    File(u32),
    /// An Atlas symbol: file index and symbol index in that file.
    Symbol { file: u32, sym: u32 },
}

/// Mapping counts of one language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupMapStats {
    pub docs: u64,
    pub docs_matched: u64,
    /// SCIP definitions by suffix label: (total, mapped to an Atlas node).
    pub definitions: BTreeMap<&'static str, (u64, u64)>,
    /// Atlas symbols in matched files.
    pub atlas_symbols: u64,
    /// Of those, the ones no SCIP definition mapped to, by kind label.
    pub atlas_without_definition: BTreeMap<&'static str, u64>,
}

impl GroupMapStats {
    /// Share of SCIP function and method definitions mapped to an Atlas
    /// node; `None` when there are none.
    pub fn callable_rate(&self) -> Option<f64> {
        let (t, m) = self
            .definitions
            .get(Suffix::Method.label())
            .copied()
            .unwrap_or((0, 0));
        (t > 0).then(|| m as f64 / t as f64)
    }
}

/// The mapping of one index onto one repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScipMap {
    /// Per document: the Atlas file index with the same path.
    pub doc_file: Vec<Option<u32>>,
    /// Per Atlas file: the document with the same path.
    pub file_doc: Vec<Option<u32>>,
    /// Per symbol.
    pub target: Vec<Target>,
    /// Per symbol: the document of its first definition.
    pub def_doc: Vec<Option<u32>>,
    /// Atlas symbols some SCIP symbol maps to.
    pub mapped_nodes: std::collections::HashSet<NodeId>,
    /// Documents with no Atlas file, all languages.
    pub docs_unmatched: Vec<String>,
    pub groups: BTreeMap<LangGroup, GroupMapStats>,
}

/// A module or file symbol: a namespace descriptor, or Python's module
/// marker (`` `pkg.mod`/__init__: ``).
pub fn is_module(s: &SymInfo) -> bool {
    s.suffix == Suffix::Namespace || (s.suffix == Suffix::Meta && s.name == "__init__")
}

fn kind_label(k: Option<SymbolKind>) -> &'static str {
    match k {
        Some(SymbolKind::Function) => "function",
        Some(SymbolKind::Method) => "method",
        Some(SymbolKind::Class) => "class",
        Some(SymbolKind::Struct) => "struct",
        Some(SymbolKind::Trait) => "trait",
        Some(SymbolKind::Interface) => "interface",
        Some(SymbolKind::Enum) => "enum",
        Some(SymbolKind::Constant) => "constant",
        Some(SymbolKind::Type) => "type",
        None => "unknown",
    }
}

/// The Atlas node a definition of `sym` at `line` of `file` maps to: the
/// file for a module symbol, else the innermost symbol of the same short
/// name whose lines contain it. `file.symbols` carry short names.
pub fn definition_target(file_idx: u32, file: &AtlasFile, sym: &SymInfo, line: u32) -> Target {
    if is_module(sym) {
        return Target::File(file_idx);
    }
    if sym.name.is_empty() {
        return Target::Unmapped;
    }
    // scip-typescript names constructors `<constructor>`; Atlas `constructor`.
    let name = match sym.name.as_str() {
        "<constructor>" => "constructor",
        n => n,
    };
    match file.innermost(line, |s| s.name == name) {
        Some(i) => Target::Symbol {
            file: file_idx,
            sym: i as u32,
        },
        None => Target::Unmapped,
    }
}

/// Maps `index` onto `repo`. Documents are matched to files by path bytes;
/// a symbol takes the target of its first definition (documents in path
/// order, then line); symbols with no definition in the index are external.
pub fn map_index(index: &ScipIndex, repo: &AtlasRepo) -> ScipMap {
    let by_path: HashMap<&str, u32> = repo
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.as_str(), i as u32))
        .collect();
    let mut m = ScipMap {
        doc_file: Vec::with_capacity(index.docs.len()),
        file_doc: vec![None; repo.files.len()],
        target: vec![Target::External; index.symbols.len()],
        def_doc: vec![None; index.symbols.len()],
        ..ScipMap::default()
    };
    for (di, d) in index.docs.iter().enumerate() {
        let f = by_path.get(d.path.as_str()).copied();
        // A left-out file still counts as matched for the root check.
        let matched = f.is_some();
        let f = f.filter(|&i| !repo.files[i as usize].skip);
        m.doc_file.push(f);
        if let Some(f) = f {
            m.file_doc[f as usize] = Some(di as u32);
        }
        if !matched {
            m.docs_unmatched.push(d.path.clone());
        }
        let Some(g) = LangGroup::of_path(&d.path) else {
            continue;
        };
        let gs = m.groups.entry(g).or_default();
        gs.docs += 1;
        gs.docs_matched += u64::from(matched);
    }
    for (di, d) in index.docs.iter().enumerate() {
        let file = m.doc_file[di];
        let group = LangGroup::of_path(&d.path);
        for o in d.occs.iter().filter(|o| o.definition) {
            let id = o.sym as usize;
            if m.def_doc[id].is_some() {
                continue;
            }
            m.def_doc[id] = Some(di as u32);
            let info = index.sym(o.sym);
            let t = match file {
                Some(f) => definition_target(f, &repo.files[f as usize], info, o.line),
                None => Target::Unmapped,
            };
            m.target[id] = t;
            if let Some(g) = group {
                let e = m
                    .groups
                    .entry(g)
                    .or_default()
                    .definitions
                    .entry(info.suffix.label())
                    .or_default();
                e.0 += 1;
                e.1 += u64::from(matches!(t, Target::File(_) | Target::Symbol { .. }));
            }
            if let Target::Symbol { file, sym } = t {
                m.mapped_nodes
                    .insert(repo.files[file as usize].symbols[sym as usize].id);
            }
        }
    }
    for (fi, f) in repo.files.iter().enumerate() {
        if m.file_doc[fi].is_none() {
            continue;
        }
        let Some(g) = f.group() else { continue };
        let gs = m.groups.entry(g).or_default();
        for s in &f.symbols {
            gs.atlas_symbols += 1;
            if !m.mapped_nodes.contains(&s.id) {
                *gs.atlas_without_definition
                    .entry(kind_label(s.kind))
                    .or_default() += 1;
            }
        }
    }
    m
}

impl ScipMap {
    pub fn target_of(&self, sym: SymId) -> Target {
        self.target[sym as usize]
    }
}
