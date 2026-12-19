//! Exact edges from a SCIP index (SDD 18.3 step 1, story #309).
//!
//! [`scip_edges`] turns one document's occurrences into the edge and site
//! rows of its file, at Atlas's grain, with the same rules as the ground
//! truth of [`super::truth`] (so the accuracy harness and the import agree)
//! and the kinds of SDD 6.1:
//!
//! - a reference on an import line of the document: an `Imports` edge from
//!   the file to the file the target is defined in, and nothing else;
//! - another reference to a function or method: `Calls`; to a class,
//!   struct, trait, interface, enum or type: `UsesType`; from the
//!   innermost symbol containing the line, else the file;
//! - an `is_implementation` relationship between two mapped symbols:
//!   `Inherits`, at the implementing symbol's definition line;
//! - constants, fields, modules away from an import line, locals and
//!   anything Atlas has no node for: no edge (the last two are counted).
//!
//! Every edge is `Exact`. A file is owned by its site file, as for the
//! resolver's edges.

use std::collections::HashMap;

use atlas_core::{Confidence, EdgeKind, NodeId, SymbolKind};

use super::map::{AtlasFile, AtlasRepo, ScipMap, Target, is_module};
use super::read::{Occ, ScipIndex};
use super::truth::{import_target, statement_of};
use crate::core::{Collector, EdgeOut, FileEdges, ResolveStats, SiteOut};

/// What one document gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScipFile {
    /// Edges and sites, ordered as the resolver's are.
    pub edges: FileEdges,
    /// Reference occurrences to symbols of the repository that Atlas has
    /// no node for (constructors, macro-generated items, files Atlas does
    /// not hold): no edge could be stored.
    pub not_stored: u64,
}

/// The implementing symbol's relationships, by document: the pairs whose
/// implementer is first defined in that document.
pub fn implementations_by_doc(index: &ScipIndex, map: &ScipMap) -> HashMap<u32, Vec<(u32, u32)>> {
    let mut out: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for &(a, b) in &index.implementations {
        if let Some(d) = map.def_doc[a as usize] {
            out.entry(d).or_default().push((a, b));
        }
    }
    out
}

/// The kind of edge a reference to the symbol `sym` of `file` gives, if
/// any.
pub fn kind_of_target(kind: Option<SymbolKind>) -> Option<EdgeKind> {
    match kind? {
        SymbolKind::Function | SymbolKind::Method => Some(EdgeKind::Calls),
        SymbolKind::Class
        | SymbolKind::Struct
        | SymbolKind::Trait
        | SymbolKind::Interface
        | SymbolKind::Enum
        | SymbolKind::Type => Some(EdgeKind::UsesType),
        SymbolKind::Constant => None,
    }
}

fn node_of(map: &ScipMap, repo: &AtlasRepo, sym: u32) -> Option<(NodeId, Option<SymbolKind>)> {
    match map.target[sym as usize] {
        Target::Symbol { file, sym } => {
            let s = &repo.files[file as usize].symbols[sym as usize];
            Some((s.id, s.kind))
        }
        _ => None,
    }
}

/// Edges of the file `file_idx` from its document `doc`. `file.import_spans`
/// must be known (the caller skips a file whose imports it cannot read);
/// `impls` is [`implementations_by_doc`]'s entry for the document.
pub fn scip_edges(
    index: &ScipIndex,
    map: &ScipMap,
    repo: &AtlasRepo,
    file_idx: u32,
    doc: u32,
    impls: &[(u32, u32)],
) -> ScipFile {
    let file: &AtlasFile = &repo.files[file_idx as usize];
    let d = &index.docs[doc as usize];
    let spans = file.import_spans.as_deref().unwrap_or(&[]);
    let mut col = Collector::new(file.id);
    let mut not_stored = 0u64;
    // The last module occurrence of each import statement.
    let mut last_module: HashMap<usize, usize> = HashMap::new();
    for (oi, o) in d.occs.iter().enumerate() {
        if !o.definition
            && is_module(index.sym(o.sym))
            && let Some(s) = statement_of(spans, o.line)
        {
            last_module.insert(s, oi);
        }
    }
    for (oi, o) in d.occs.iter().enumerate() {
        if o.definition {
            continue;
        }
        if let Some(s) = statement_of(spans, o.line) {
            let last = last_module.get(&s) == Some(&oi);
            if let Some(b) = import_target(map, index, o, last)
                && b != file_idx
            {
                col.push(
                    file.id,
                    repo.files[b as usize].id,
                    EdgeKind::Imports,
                    o.line,
                    Confidence::Exact,
                    None,
                );
            }
            continue;
        }
        reference(index, map, repo, file, o, &mut col, &mut not_stored);
    }
    for &(a, b) in impls {
        let (Some((src, _)), Some((dst, _))) = (node_of(map, repo, a), node_of(map, repo, b))
        else {
            continue;
        };
        let Some(line) = d
            .occs
            .iter()
            .find(|o| o.definition && o.sym == a)
            .map(|o| o.line)
        else {
            continue;
        };
        if src != dst {
            col.push(src, dst, EdgeKind::Inherits, line, Confidence::Exact, None);
        }
    }
    let mut edges = col.finish(ResolveStats::default());
    // SCIP columns are not verified UTF-8 offsets. On a symbol boundary
    // the same line can belong to a sibling or to top-level code. Preserve
    // the existing edge projection but never guess the caller for navigation.
    let boundaries: std::collections::HashSet<_> = file
        .symbols
        .iter()
        .flat_map(|s| [s.start_line, s.end_line])
        .collect();
    for call in &mut edges.calls {
        if call.src != file.id && boundaries.contains(&call.line) {
            call.projected_src = Some(call.src);
            call.src = file.id;
        }
    }
    edges.calls.sort_unstable();
    ScipFile { edges, not_stored }
}

fn reference(
    index: &ScipIndex,
    map: &ScipMap,
    repo: &AtlasRepo,
    file: &AtlasFile,
    o: &Occ,
    col: &mut Collector,
    not_stored: &mut u64,
) {
    match map.target[o.sym as usize] {
        Target::External | Target::File(_) => {}
        Target::Unmapped => {
            // A callable or type of this repository with no node.
            if matches!(
                index.sym(o.sym).suffix,
                super::Suffix::Method | super::Suffix::Type
            ) {
                *not_stored += 1;
            }
        }
        Target::Symbol { .. } => {
            let Some((dst, kind)) = node_of(map, repo, o.sym) else {
                return;
            };
            let Some(ek) = kind_of_target(kind) else {
                return;
            };
            let src = match file.innermost(o.line, |_| true) {
                Some(i) => file.symbols[i].id,
                None => file.id,
            };
            if src != dst {
                col.push(src, dst, ek, o.line, Confidence::Exact, None);
            }
        }
    }
}

/// Whether the index fills `is_implementation` relationships, so that
/// `Inherits` edges come from it.
pub fn has_relationships(index: &ScipIndex) -> bool {
    !index.implementations.is_empty()
}

/// The edges a covered file stores: the resolver's edges of kinds SCIP does
/// not express, and the SCIP edges. `Imports`, `Calls` and `UsesType` of the
/// resolver are dropped; a resolver `Inherits` edge is dropped only where
/// SCIP gave an `Inherits` edge from the same source. Edges and sites are
/// ordered as [`FileEdges`] documents.
pub fn merge_file_edges(resolver: FileEdges, scip: FileEdges) -> FileEdges {
    let covered: std::collections::HashSet<NodeId> = scip
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Inherits)
        .map(|e| e.src)
        .collect();
    let keep = |k: EdgeKind, src: NodeId| match k {
        EdgeKind::Imports | EdgeKind::Calls | EdgeKind::UsesType => false,
        EdgeKind::Inherits => !covered.contains(&src),
        _ => true,
    };
    let mut edges: Vec<EdgeOut> = resolver
        .edges
        .into_iter()
        .filter(|e| keep(e.kind, e.src))
        .chain(scip.edges)
        .collect();
    edges.sort_unstable_by_key(|e| (e.src.as_i64(), e.dst.as_i64(), e.kind.value()));
    let mut sites: Vec<SiteOut> = resolver
        .sites
        .into_iter()
        .filter(|s| keep(s.kind, s.src))
        .chain(scip.sites)
        .collect();
    sites.sort_unstable_by_key(|s| (s.line, s.src.as_i64(), s.dst.as_i64(), s.kind.value()));
    FileEdges {
        file: resolver.file,
        edges,
        sites,
        calls: scip.calls,
        stats: resolver.stats,
    }
}
