//! Building store rows from the walk, the containment tree and parse results
//! (SDD 18.4 `node`, `metric`).

use atlas_core::identity::{SymbolKey, symbol_ordinals};
use atlas_core::{FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::NodeRow;
use atlas_parse::{FileParse, ParseProblem, Queries};
use atlas_walk::{FileEntry, Parent};

/// Whether the parse stage reads and parses `f`: a regular file under the
/// size limit (`f.parse`), not generated, vendored or minified, in a
/// language with a grammar. The one predicate for the cold index and for
/// incremental updates (#82).
pub fn should_parse(f: &FileEntry, queries: &Queries) -> bool {
    f.parse
        && !f.is_symlink
        && !matches!(f.kind, FileKind::Generated | FileKind::Vendored)
        && !f.flags.contains(NodeFlags::GENERATED)
        && !f.flags.contains(NodeFlags::VENDORED)
        && !f.flags.contains(NodeFlags::MINIFIED)
        && queries.languages().any(|l| l == f.lang)
}

/// The last component of `path` as text, lossily.
pub(crate) fn base_name(path: &RepoPath) -> String {
    String::from_utf8_lossy(path.file_name().unwrap_or_default()).into_owned()
}

/// The id of a tree parent.
pub(crate) fn parent_id(p: Parent, unit_ids: &[NodeId], module_ids: &[NodeId]) -> Option<NodeId> {
    match p {
        Parent::None => None,
        Parent::Unit(i) => Some(unit_ids[i]),
        Parent::Module(i) => Some(module_ids[i]),
    }
}

/// A unit or module row.
pub(crate) fn container_row(
    id: NodeId,
    parent: Option<NodeId>,
    kind: NodeKind,
    path: &RepoPath,
    name: String,
) -> NodeRow {
    NodeRow {
        id,
        parent,
        kind,
        subkind: Subkind(0),
        name,
        path: path.clone(),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Other,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

/// The row of a file as the walk sees it. `parsed_later` says whether the
/// parse stage will read it.
pub(crate) fn file_row(
    id: NodeId,
    parent: Option<NodeId>,
    path: &RepoPath,
    f: &FileEntry,
    parsed_later: bool,
    queries: &Queries,
) -> NodeRow {
    let mut flags = f.flags;
    let code = matches!(f.kind, FileKind::Source | FileKind::Test);
    if !parsed_later {
        if queries.languages().any(|l| l == f.lang) {
            // A grammar exists but the file is skipped: too large,
            // generated, vendored, minified or unreadable.
            flags.insert(NodeFlags::NOT_PARSED);
        } else if code && f.lang != Lang::Other {
            // A language Atlas knows but has no grammar for (SDD 17.3).
            flags.insert(NodeFlags::STRUCTURE_ONLY);
        }
    }
    if f.scan
        .as_ref()
        .is_some_and(|s| s.total_lines > atlas_parse::VERY_LARGE_LINES)
    {
        flags.insert(NodeFlags::VERY_LARGE);
    }
    NodeRow {
        id,
        parent,
        kind: NodeKind::File,
        subkind: f.kind.into(),
        name: base_name(path),
        path: path.clone(),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: f.lang,
        flags,
        content_hash: f.hash,
    }
}

/// The problem of a file the parse stage will not read: over the size limit,
/// or one the walk could not read. Files left out on purpose (generated,
/// vendored, minified, links) and languages without a grammar (their flag
/// says so) have none.
pub(crate) fn skipped_problem(
    f: &FileEntry,
    queries: &Queries,
    max_parse: u64,
) -> Option<ParseProblem> {
    let on_purpose = f.is_symlink
        || matches!(f.kind, FileKind::Generated | FileKind::Vendored)
        || f.flags.contains(NodeFlags::GENERATED)
        || f.flags.contains(NodeFlags::VENDORED)
        || f.flags.contains(NodeFlags::MINIFIED);
    if on_purpose || !queries.languages().any(|l| l == f.lang) {
        return None;
    }
    if f.size > max_parse {
        Some(ParseProblem::TooLarge { bytes: f.size })
    } else if !f.parse {
        Some(ParseProblem::Unreadable)
    } else {
        None
    }
}

/// Metric rows for a problem; the metrics a file does not have are in
/// `clear`, so a fixed file loses its old values.
pub(crate) fn problem_metrics(
    id: NodeId,
    problem: Option<&ParseProblem>,
    set: &mut Vec<(NodeId, MetricKey, f64)>,
) {
    let (count, line) = problem.map_or((None, None), ParseProblem::metrics);
    if let Some(v) = count {
        set.push((id, MetricKey::ParseErrorCount, v));
    }
    if let Some(v) = line {
        set.push((id, MetricKey::FirstErrorLine, v));
    }
}

/// The metrics of a file known from the walk alone: bytes, all lines and
/// non-blank lines. Binary and unread files count zero lines.
pub(crate) fn walk_metrics(id: NodeId, f: &FileEntry, out: &mut Vec<(NodeId, MetricKey, f64)>) {
    let (total, non_blank) = match f.scan.as_deref() {
        Some(s) if !s.binary => (s.total_lines, s.non_blank_lines),
        _ => (0, 0),
    };
    out.push((id, MetricKey::Bytes, f.size as f64));
    out.push((id, MetricKey::TotalLines, f64::from(total)));
    out.push((id, MetricKey::Loc, f64::from(non_blank)));
    out.push((id, MetricKey::SymbolCount, 0.0));
}

/// Update a file row with what parsing learned: the hash of the bytes
/// actually parsed, the test marker, error and size flags.
pub(crate) fn apply_parse(row: &mut NodeRow, fp: &FileParse, hash: [u8; 32]) {
    row.content_hash = Some(hash);
    if fp.has_test_marker && row.subkind == Subkind::from(FileKind::Source) {
        row.subkind = FileKind::Test.into();
        row.flags.insert(NodeFlags::TEST);
    }
    let failed = !fp.outcome.parsed || fp.outcome.timed_out || fp.outcome.too_deep;
    row.flags.set(NodeFlags::NOT_PARSED, failed);
    row.flags.set(
        NodeFlags::PARSE_ERRORS,
        matches!(fp.problem, Some(ParseProblem::SyntaxErrors { .. })),
    );
    row.flags.set(NodeFlags::VERY_LARGE, fp.lines.very_large());
}

/// Metrics of a parsed file, and of its functions and methods (`ids` are
/// the symbols' node ids in the order of `fp.symbols`).
pub(crate) fn parse_metrics(
    id: NodeId,
    fp: &FileParse,
    ids: &[NodeId],
    bytes: u64,
    out: &mut Vec<(NodeId, MetricKey, f64)>,
) {
    out.push((id, MetricKey::Bytes, bytes as f64));
    out.push((id, MetricKey::TotalLines, f64::from(fp.lines.total)));
    out.push((id, MetricKey::Loc, f64::from(fp.lines.code)));
    out.push((id, MetricKey::SymbolCount, fp.symbols.len() as f64));
    if let Some(c) = fp.complexity {
        out.push((id, MetricKey::FileComplexity, f64::from(c)));
    }
    let exported = fp.symbols.iter().filter(|s| s.exported).count();
    out.push((id, MetricKey::ExportedCount, exported as f64));
    if let Some(m) = fp
        .symbols
        .iter()
        .map(|s| s.complexity)
        .max()
        .filter(|&m| m > 0)
    {
        out.push((id, MetricKey::MaxComplexity, f64::from(m)));
    }
    for (s, &sid) in fp.symbols.iter().zip(ids) {
        if s.complexity > 0 {
            out.push((sid, MetricKey::Complexity, f64::from(s.complexity)));
        }
    }
}

/// The identity keys of parsed symbols, in source order.
pub(crate) fn parsed_keys(fp: &FileParse) -> Vec<SymbolKey<'_>> {
    fp.symbols
        .iter()
        .map(|s| SymbolKey {
            qualified: &s.qualified,
            kind: s.kind,
            ordinal: s.ordinal,
        })
        .collect()
}

/// The identity keys of a file's stored symbols. The `name` column holds
/// the qualified name; the ordinal is recomputed in source order (start
/// line, then outer before inner, then id).
pub(crate) fn known_keys(stored: &mut [NodeRow]) -> Vec<(NodeId, SymbolKey<'_>)> {
    stored.sort_by(|a, b| {
        (a.start_line, std::cmp::Reverse(a.end_line), a.id).cmp(&(
            b.start_line,
            std::cmp::Reverse(b.end_line),
            b.id,
        ))
    });
    let kinds: Vec<_> = stored
        .iter()
        .map(|r| r.subkind.symbol_kind(NodeKind::Symbol))
        .collect();
    let ordinals = symbol_ordinals(
        stored
            .iter()
            .zip(&kinds)
            .filter_map(|(r, k)| Some((r.name.as_str(), (*k)?))),
    );
    stored
        .iter()
        .zip(kinds)
        .filter_map(|(r, k)| Some((r.id, r.name.as_str(), k?)))
        .zip(ordinals)
        .map(|((id, qualified, kind), ordinal)| {
            (
                id,
                SymbolKey {
                    qualified,
                    kind,
                    ordinal,
                },
            )
        })
        .collect()
}

/// Symbol rows of one parsed file, given their ids (parallel to
/// `fp.symbols`).
pub(crate) fn symbol_rows(file: &NodeRow, fp: &FileParse, ids: &[NodeId], out: &mut Vec<NodeRow>) {
    for (s, &id) in fp.symbols.iter().zip(ids) {
        let mut flags = NodeFlags::EMPTY;
        flags.set(NodeFlags::EXPORTED, s.exported);
        flags.set(NodeFlags::TEST, s.test);
        let parent = s
            .parent
            .and_then(|p| ids.get(p as usize).copied())
            .unwrap_or(file.id);
        out.push(NodeRow {
            id,
            parent: Some(parent),
            kind: NodeKind::Symbol,
            subkind: s.kind.into(),
            name: s.qualified.clone(),
            path: file.path.clone(),
            file: Some(file.id),
            start_line: s.start_line,
            end_line: s.end_line,
            lang: file.lang,
            flags,
            content_hash: None,
        });
    }
}

/// Bind cached symbol indices to this file's ids, even on a cache hit
/// shared with another path.
pub(crate) fn error_rows(
    fp: &FileParse,
    ids: &[NodeId],
) -> Vec<atlas_core::failure::ErrorFact<NodeId>> {
    fp.error_facts
        .iter()
        .map(|f| f.map_symbol(|i| ids[i as usize]))
        .collect()
}
