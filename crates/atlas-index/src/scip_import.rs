//! The SCIP step of the resolve stage (story #309): read an index file,
//! check each document against the file on disk, and give the Exact edges
//! of the files it covers. [`crate::links`] merges them with the resolver's.
//!
//! Nothing here runs an indexer or any code of the repository: only the
//! index file and the repository's files are read.

use std::path::Path;

use atlas_core::{AtlasError, EdgeKind, Lang, NodeId, Result};
use atlas_resolve::core::SymbolIn;
use atlas_resolve::scip::import::ScipFile;
use atlas_resolve::scip::{
    self, AtlasFile, AtlasRepo, AtlasSymbol, Refusal, ScipIndex, check_doc_names, check_mapping,
    check_root, import_spans, map_index,
};
use rayon::prelude::*;

/// A document whose definitions have their name on their line in less than
/// this share is taken as made from another version of the file.
const MIN_DOC_NAMES: f64 = 0.9;

/// Meta keys of the imported index (empty when none).
pub mod meta {
    pub const SCIP_BLAKE3: &str = "scip_blake3";
    pub const SCIP_TOOL: &str = "scip_tool";
    pub const SCIP_DOCUMENTS: &str = "scip_documents_used";
}

/// What the SCIP step did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScipSummary {
    /// BLAKE3 of the index file, hex.
    pub blake3: String,
    pub tool: String,
    pub tool_version: String,
    /// Documents in the index.
    pub documents: u64,
    /// Documents checked against their file whose edges replaced the
    /// resolver's, and that gave at least one exact edge.
    pub used: u64,
    /// Documents checked and fresh that gave no exact edge (nothing in them
    /// the index could tie to a symbol of the store): the file's edges are
    /// the index's, so empty.
    pub empty: u64,
    /// Documents skipped because the file on disk is not what the index
    /// was made from.
    pub stale: u64,
    /// Documents skipped because their file's imports are unknown (not
    /// parsed, no references extracted): the resolver's edges stay.
    pub unusable: u64,
    /// Documents with no file in the store (languages Atlas does not read).
    pub unmatched: u64,
    /// Exact edges written, by kind: imports, calls, uses type, inherits.
    pub by_kind: [u64; 4],
    pub exact_edges: u64,
    /// References to symbols of the repository with no Atlas node.
    pub not_stored: u64,
    /// Whether `Inherits` edges come from the index (it has relationships).
    pub inherits_from_index: bool,
    pub read_ms: f64,
    pub import_ms: f64,
}

/// One file of the store, as the import needs it.
pub struct CoverFile<'a> {
    pub id: NodeId,
    /// Path relative to the repository root, `/`-separated.
    pub path: String,
    pub lang: Lang,
    pub symbols: &'a [SymbolIn],
    /// Line of each import statement; `None` when unknown.
    pub import_lines: Option<Vec<u32>>,
    /// The stored content hash.
    pub hash: Option<[u8; 32]>,
}

/// The Exact edges per file (indexed like the files given), and the
/// summary.
pub struct Plan {
    pub by_file: Vec<Option<ScipFile>>,
    pub summary: ScipSummary,
}

fn refused(r: Refusal) -> AtlasError {
    AtlasError::Invalid(format!("the SCIP index is refused: {r}"))
}

/// BLAKE3 of a file, read in pieces.
pub fn hash_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| AtlasError::Invalid(format!("cannot read the SCIP index: {e}")))?;
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut f, &mut h)
        .map_err(|e| AtlasError::Invalid(format!("cannot read the SCIP index: {e}")))?;
    Ok(h.finalize().to_hex().to_string())
}

enum Verdict {
    Ok(Vec<(u32, u32)>),
    Stale,
    Unusable,
}

/// Plans the import of `index` over `files` (ordered by path). `read` gives
/// a file's bytes as the file on disk now has them.
pub fn plan(
    pool: &rayon::ThreadPool,
    index: &ScipIndex,
    files: &[CoverFile<'_>],
    read: &(dyn Fn(usize) -> Option<Vec<u8>> + Sync),
) -> Result<Plan> {
    let started = std::time::Instant::now();
    let mut repo = AtlasRepo {
        files: files
            .iter()
            .map(|f| {
                let mut symbols: Vec<AtlasSymbol> = f
                    .symbols
                    .iter()
                    .map(|s| AtlasSymbol {
                        id: s.id,
                        name: s.name.clone(),
                        kind: Some(s.kind),
                        start_line: s.start_line,
                        end_line: s.end_line,
                    })
                    .collect();
                symbols.sort_by_key(|s| (s.start_line, s.end_line, s.id));
                AtlasFile {
                    id: f.id,
                    path: f.path.clone(),
                    lang: f.lang,
                    symbols,
                    import_spans: None,
                    skip: false,
                }
            })
            .collect(),
    };
    let by_path: std::collections::HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.as_str(), i))
        .collect();
    // Check each document against its file.
    let verdicts: Vec<Option<(usize, Verdict)>> = pool.install(|| {
        index
            .docs
            .par_iter()
            .enumerate()
            .map(|(di, d)| {
                let fi = *by_path.get(d.path.as_str())?;
                let f = &files[fi];
                let (Some(hash), Some(lines)) = (f.hash, f.import_lines.as_ref()) else {
                    return Some((fi, Verdict::Unusable));
                };
                let Some(bytes) = read(fi) else {
                    return Some((fi, Verdict::Stale));
                };
                if *blake3::hash(&bytes).as_bytes() != hash {
                    return Some((fi, Verdict::Stale));
                }
                // The indexer's stored text can differ in line endings from the
                // checkout; then the names on their lines decide.
                let fresh = d.text_hash == Some(hash)
                    || check_doc_names(index, di, &bytes)
                        .rate()
                        .is_none_or(|r| r >= MIN_DOC_NAMES);
                if !fresh {
                    return Some((fi, Verdict::Stale));
                }
                Some((fi, Verdict::Ok(import_spans(&bytes, lines))))
            })
            .collect()
    });
    let mut s = ScipSummary {
        blake3: String::new(),
        tool: index.meta.tool_name.clone(),
        tool_version: index.meta.tool_version.clone(),
        documents: index.docs.len() as u64,
        inherits_from_index: scip::import::has_relationships(index),
        ..ScipSummary::default()
    };
    let mut ok: Vec<(usize, usize)> = Vec::new(); // (doc, file)
    for (di, v) in verdicts.into_iter().enumerate() {
        match v {
            None => s.unmatched += 1,
            Some((_, Verdict::Stale)) => s.stale += 1,
            Some((_, Verdict::Unusable)) => s.unusable += 1,
            Some((fi, Verdict::Ok(spans))) => {
                repo.files[fi].import_spans = Some(spans);
                ok.push((di, fi));
            }
        }
    }
    // Files whose document is not used are left out of the mapping, so no
    // symbol defined there maps to a node by a stale line.
    let used: std::collections::HashSet<usize> = ok.iter().map(|&(_, f)| f).collect();
    for d in &index.docs {
        if let Some(&fi) = by_path.get(d.path.as_str())
            && !used.contains(&fi)
        {
            repo.files[fi].skip = true;
        }
    }
    let map = map_index(index, &repo);
    check_root(&map, None).map_err(refused)?;
    let matched = s.documents - s.unmatched;
    if matched > 0 && s.stale * 2 > matched {
        return Err(AtlasError::Invalid(format!(
            "the SCIP index is refused: {} of {matched} documents do not match the files on \
             disk; the index was made at another commit or of another repository",
            s.stale
        )));
    }
    check_mapping(&map, None).map_err(refused)?;
    let impls = scip::import::implementations_by_doc(index, &map);
    let none: Vec<(u32, u32)> = Vec::new();
    let done: Vec<(usize, ScipFile)> = pool.install(|| {
        ok.par_iter()
            .map(|&(di, fi)| {
                let im = impls.get(&(di as u32)).unwrap_or(&none);
                let f = scip::import::scip_edges(index, &map, &repo, fi as u32, di as u32, im);
                (fi, f)
            })
            .collect()
    });
    let mut by_file: Vec<Option<ScipFile>> = (0..files.len()).map(|_| None).collect();
    for (fi, f) in done {
        if f.edges.edges.is_empty() {
            s.empty += 1;
        } else {
            s.used += 1;
        }
        s.not_stored += f.not_stored;
        for e in &f.edges.edges {
            let k = match e.kind {
                EdgeKind::Imports => 0,
                EdgeKind::Calls => 1,
                EdgeKind::UsesType => 2,
                _ => 3,
            };
            s.by_kind[k] += 1;
            s.exact_edges += 1;
        }
        by_file[fi] = Some(f);
    }
    s.import_ms = started.elapsed().as_secs_f64() * 1e3;
    Ok(Plan {
        by_file,
        summary: s,
    })
}
