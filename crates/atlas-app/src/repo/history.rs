//! The History tab's data (#503): git history of a file, or in total of a
//! container, read from the index store and the graph. Pure functions over a
//! [`Graph`] and a read-only [`Store`]; no main thread, no Tauri.
//!
//! Names only: the store keeps e-mail addresses too, and this module never
//! reads them (`Store::author_names` selects the name column alone).

use std::collections::HashMap;

use atlas_api::history::{
    AuthorBasis, HistoryAuthor, HistoryFile, HistoryInfo, HistoryScope, MAX_AUTHORS, MAX_BUSIEST,
    MAX_TOGETHER,
};
use atlas_api::{ApiError, ErrorCode};
use atlas_core::{EdgeKind, NodeKind};
use atlas_graph::memory::SYMBOL_BIT;
use atlas_graph::query::files_under;
use atlas_graph::{Graph, Store};

fn db(e: atlas_core::AtlasError) -> ApiError {
    ApiError::new(
        ErrorCode::Internal,
        format!("the index cannot be read: {e}"),
    )
}

fn share(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64).min(1.0)
    }
}

/// The History tab's answer for `id`: a file, a symbol (its file) or a
/// module, unit or region. `notFound` for any other node or an unknown id.
pub fn history_info(
    g: &Graph,
    store: &Store,
    id: atlas_core::NodeId,
) -> Result<HistoryInfo, ApiError> {
    let not_found = || ApiError::new(ErrorCode::NotFound, "no history for this node");
    let mut ix = g.ix(id).ok_or_else(not_found)?;
    let mut of_file = None;
    if ix & SYMBOL_BIT != 0 {
        // Bounded: a parent chain never loops, but a corrupt one must not hang.
        let mut up = None;
        for _ in 0..64 {
            let Some(p) = g.parent(ix) else { break };
            ix = p;
            if g.kind(ix) == NodeKind::File {
                up = Some(ix);
                break;
            }
        }
        ix = up.ok_or_else(not_found)?;
        of_file = Some(g.id(ix).into());
    }
    let (scope, files): (HistoryScope, Vec<atlas_core::NodeId>) = match g.kind(ix) {
        NodeKind::File => (HistoryScope::File, vec![g.id(ix)]),
        NodeKind::Module | NodeKind::Unit | NodeKind::Region => (
            HistoryScope::Container,
            files_under(g, ix).into_iter().map(|f| g.id(f)).collect(),
        ),
        _ => return Err(not_found()),
    };

    let histories = store.file_histories(&files).map_err(db)?;
    let commits: u64 = histories.iter().map(|h| u64::from(h.commits)).sum();
    let first = histories.iter().map(|h| h.first).min();
    let last = histories.iter().map(|h| h.last).max();

    let totals = store.author_totals(&files).map_err(db)?;
    // Lines only when blame is whole: while it is partly stored, shares over
    // the files blamed so far would be wrong.
    let blame_done = store
        .meta(atlas_graph::schema::meta_key::BLAME_COMPLETE)
        .map_err(db)?
        .as_deref()
        == Some("1");
    let basis = if blame_done && totals.iter().any(|t| t.lines > 0) {
        AuthorBasis::Lines
    } else {
        AuthorBasis::Commits
    };
    let key = |t: &atlas_graph::AuthorTotals| {
        if basis == AuthorBasis::Lines {
            t.lines
        } else {
            t.commits
        }
    };
    let whole: u64 = totals.iter().map(key).sum();
    let mut ranked: Vec<&atlas_graph::AuthorTotals> =
        totals.iter().filter(|t| key(t) > 0).collect();
    ranked.sort_by(|a, b| key(b).cmp(&key(a)).then(a.author.cmp(&b.author)));
    let authors_total = ranked.len() as u32;
    ranked.truncate(MAX_AUTHORS);
    let names: HashMap<u32, String> = store
        .author_names(&ranked.iter().map(|t| t.author).collect::<Vec<_>>())
        .map_err(db)?
        .into_iter()
        .collect();
    let authors = ranked
        .iter()
        .map(|t| HistoryAuthor {
            name: names.get(&t.author).cloned().unwrap_or_default(),
            commits: t.commits.min(u64::from(u32::MAX)) as u32,
            lines: t.lines.min(u64::from(u32::MAX)) as u32,
            share: share(key(t), whole),
        })
        .collect();

    let named = |file: atlas_core::NodeId| -> Option<(String, String)> {
        let n = g
            .ix(file)
            .filter(|n| n & SYMBOL_BIT == 0 && g.is_live(*n))?;
        Some((
            g.name(n).to_owned(),
            String::from_utf8_lossy(g.path(n)).into_owned(),
        ))
    };

    let mut together = Vec::new();
    let mut together_total = 0;
    if scope == HistoryScope::File && commits > 0 {
        let mut pairs: HashMap<atlas_core::NodeId, u32> = HashMap::new();
        for e in store.edges_from(g.id(ix)).map_err(db)? {
            if e.kind == EdgeKind::ChangesWith {
                pairs.insert(e.dst, e.count);
            }
        }
        for e in store.edges_to(g.id(ix)).map_err(db)? {
            if e.kind == EdgeKind::ChangesWith {
                pairs.insert(e.src, e.count);
            }
        }
        let mut rows: Vec<(atlas_core::NodeId, u32, String, String)> = pairs
            .into_iter()
            .filter_map(|(f, c)| named(f).map(|(n, p)| (f, c, n, p)))
            .collect();
        together_total = rows.len() as u32;
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.3.cmp(&b.3)));
        rows.truncate(MAX_TOGETHER);
        together = rows
            .into_iter()
            .map(|(f, c, name, path)| HistoryFile {
                id: f.into(),
                name,
                path,
                commits: c,
                share: share(u64::from(c), commits),
            })
            .collect();
    }

    let mut busiest = Vec::new();
    if scope == HistoryScope::Container {
        let mut rows: Vec<(atlas_core::NodeId, u32, String, String)> = histories
            .iter()
            .filter_map(|h| named(h.file).map(|(n, p)| (h.file, h.commits, n, p)))
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.3.cmp(&b.3)));
        rows.truncate(MAX_BUSIEST);
        busiest = rows
            .into_iter()
            .map(|(f, c, name, path)| HistoryFile {
                id: f.into(),
                name,
                path,
                commits: c,
                share: share(u64::from(c), commits),
            })
            .collect();
    }

    Ok(HistoryInfo {
        node: id.into(),
        scope,
        of_file,
        commits: commits.min(u64::from(u32::MAX)) as u32,
        files: histories.len() as u32,
        first_commit: first.map(|t| t as f64),
        last_change: last.map(|t| t as f64),
        authors_total,
        basis,
        authors,
        together,
        together_total,
        busiest,
    })
}

#[cfg(test)]
mod tests {
    use atlas_core::NodeId;
    use atlas_graph::{HistoryRow, Load};

    use super::*;
    use crate::repo::queries::tests::store;

    // The queries fixture: unit 1, modules 2 (src/a), 3 (src/b), 4 (tests);
    // files one.rs 10 and two.rs 11 (module a), three.rs 12 and four.rs 13
    // (module b); symbol alpha 100 in one.rs. one.rs and two.rs change
    // together (set to one shared commit below).
    const UNIT: u64 = 1;
    const MOD_A: u64 = 2;
    const ONE: u64 = 10;
    const TWO: u64 = 11;
    const THREE: u64 = 12;
    const ALPHA: u64 = 100;

    fn h(file: u64, t: i64, author: u32) -> HistoryRow {
        HistoryRow {
            file: NodeId(file),
            commit_time: t,
            author,
            added: 1,
            removed: 0,
        }
    }

    fn with_history(blame: bool) -> (Graph, Store) {
        let mut s = store();
        s.write(|w| {
            w.replace_authors(&[
                (1, "Author A", "a@example.invalid"),
                (2, "Author B", "b@example.invalid"),
                (3, "Author C", "c@example.invalid"),
            ])?;
            // one.rs: 4 commits; two.rs: 2; three.rs: 1.
            w.append_history(&[
                h(ONE, 1000, 1),
                h(ONE, 2000, 1),
                h(ONE, 3000, 2),
                h(ONE, 4000, 1),
                h(TWO, 2000, 2),
                h(TWO, 3000, 2),
                h(THREE, 500, 3),
            ])?;
            // one.rs and two.rs were changed by one commit in common.
            w.upsert_edges(&[atlas_graph::EdgeRow {
                src: NodeId(ONE),
                dst: NodeId(TWO),
                kind: EdgeKind::ChangesWith,
                confidence: atlas_core::Confidence::Exact,
                count: 1,
            }])?;
            if blame {
                w.set_meta(atlas_graph::schema::meta_key::BLAME_COMPLETE, "1")?;
                w.replace_blame(NodeId(ONE), &[(1, 30), (2, 70)])?;
                w.replace_blame(NodeId(TWO), &[(2, 100)])?;
                w.replace_blame(NodeId(THREE), &[(3, 50)])?;
            }
            Ok(())
        })
        .unwrap();
        let g = Graph::load(&s, Load::Everything).unwrap();
        (g, s)
    }

    fn info(g: &Graph, s: &Store, id: u64) -> Result<HistoryInfo, ApiError> {
        history_info(g, s, NodeId(id))
    }

    #[test]
    fn a_file_has_commits_authors_by_lines_and_files_that_change_with_it() {
        let (g, s) = with_history(true);
        let i = info(&g, &s, ONE).unwrap();
        assert_eq!(i.scope, HistoryScope::File);
        assert_eq!((i.commits, i.files), (4, 1));
        assert_eq!(
            (i.first_commit, i.last_change),
            (Some(1000.0), Some(4000.0))
        );
        assert_eq!(i.basis, AuthorBasis::Lines);
        let names: Vec<_> = i
            .authors
            .iter()
            .map(|a| (a.name.as_str(), a.lines, a.commits))
            .collect();
        assert_eq!(names, vec![("Author B", 70, 1), ("Author A", 30, 3)]);
        assert!((i.authors[0].share - 0.7).abs() < 1e-9);
        // two.rs changed in 1 of one.rs's 4 commits.
        assert_eq!(i.together.len(), 1);
        assert_eq!(i.together[0].path, "src/a/two.rs");
        assert_eq!(i.together[0].commits, 1);
        assert!((i.together[0].share - 0.25).abs() < 1e-9);
        // The same pair read from the other file.
        let j = info(&g, &s, TWO).unwrap();
        assert_eq!(j.together[0].path, "src/a/one.rs");
        assert!((j.together[0].share - 0.5).abs() < 1e-9);
    }

    #[test]
    fn partly_stored_blame_is_not_used_for_shares() {
        let (g, mut s) = with_history(true);
        s.write(|w| w.set_meta(atlas_graph::schema::meta_key::BLAME_COMPLETE, "0"))
            .unwrap();
        let i = info(&g, &s, ONE).unwrap();
        assert_eq!(i.basis, AuthorBasis::Commits);
    }

    #[test]
    fn without_blame_authors_are_counted_by_commits() {
        let (g, s) = with_history(false);
        let i = info(&g, &s, ONE).unwrap();
        assert_eq!(i.basis, AuthorBasis::Commits);
        assert_eq!(i.authors[0].name, "Author A");
        assert!((i.authors[0].share - 0.75).abs() < 1e-9);
    }

    #[test]
    fn a_container_sums_the_files_below_it() {
        let (g, s) = with_history(true);
        let m = info(&g, &s, MOD_A).unwrap();
        assert_eq!(m.scope, HistoryScope::Container);
        assert_eq!((m.commits, m.files), (6, 2));
        assert_eq!(
            (m.first_commit, m.last_change),
            (Some(1000.0), Some(4000.0))
        );
        assert_eq!(m.authors_total, 2);
        assert_eq!(m.authors[0].name, "Author B");
        assert_eq!(m.authors[0].lines, 170);
        assert!(m.together.is_empty());
        assert_eq!(
            m.busiest
                .iter()
                .map(|f| (f.path.as_str(), f.commits))
                .collect::<Vec<_>>(),
            vec![("src/a/one.rs", 4), ("src/a/two.rs", 2)]
        );
        // The whole unit adds three.rs.
        assert_eq!(info(&g, &s, UNIT).unwrap().commits, 7);
    }

    #[test]
    fn a_symbol_answers_for_its_file_and_a_file_without_history_is_empty() {
        let (g, s) = with_history(true);
        let sym = info(&g, &s, ALPHA).unwrap();
        assert_eq!(sym.commits, 4);
        assert_eq!(sym.of_file, Some(NodeId(ONE).into()));
        assert!(!info(&g, &s, 13).unwrap().known());
        assert_eq!(info(&g, &s, 999).unwrap_err().code, ErrorCode::NotFound);
    }

    #[test]
    fn the_answer_carries_no_address() {
        let (g, s) = with_history(true);
        let json = serde_json::to_string(&info(&g, &s, UNIT).unwrap()).unwrap();
        assert!(!json.contains('@'), "{json}");
        let json = serde_json::to_string(&info(&g, &s, ONE).unwrap()).unwrap();
        assert!(!json.contains('@'), "{json}");
    }

    #[test]
    fn lists_and_the_answer_stay_small() {
        let (g, s) = with_history(true);
        let json = serde_json::to_string(&info(&g, &s, UNIT).unwrap()).unwrap();
        assert!(json.len() < 8 * 1024);
    }

    /// Time of `history_info` on a whole synthetic repository (run by hand:
    /// `cargo test --release -p atlas-app --lib repo::history::tests::timing -- --ignored --nocapture`;
    /// `ATLAS_HISTORY_FILES`, default 100,000; 8 commits per file).
    #[test]
    #[ignore = "timing; run by hand"]
    fn timing_at_scale() {
        use atlas_core::{FileKind, Lang, NodeFlags, NodeKind, RepoPath, Subkind};
        use atlas_graph::NodeRow;
        let n: u64 = std::env::var("ATLAS_HISTORY_FILES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(100_000);
        let node = |id: u64, parent: Option<u64>, kind: NodeKind, path: String| NodeRow {
            id: NodeId(id),
            parent: parent.map(NodeId),
            kind,
            subkind: Subkind::from(FileKind::Source),
            name: path.clone(),
            path: RepoPath::try_from(path.as_str()).unwrap(),
            file: None,
            start_line: 0,
            end_line: 0,
            lang: Lang::Rust,
            flags: NodeFlags::EMPTY,
            content_hash: None,
        };
        let mut s = atlas_graph::Store::in_memory().unwrap();
        let mut rows = vec![node(1, None, NodeKind::Unit, String::new())];
        rows.extend((0..n).map(|i| node(100 + i, Some(1), NodeKind::File, format!("src/f{i}.rs"))));
        let hist: Vec<HistoryRow> = (0..n)
            .flat_map(|i| (0..8).map(move |c| h(100 + i, 1000 + c as i64, 1 + (i % 7) as u32)))
            .collect();
        s.write(|w| {
            w.upsert_nodes(&rows)?;
            w.replace_authors(
                &(1..=7)
                    .map(|a| (a, "Author", "a@example.invalid"))
                    .collect::<Vec<_>>(),
            )?;
            w.append_history(&hist)?;
            w.set_meta(atlas_graph::schema::meta_key::BLAME_COMPLETE, "1")
        })
        .unwrap();
        let g = Graph::load(&s, Load::Structure).unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let i = info(&g, &s, 1).unwrap();
            eprintln!(
                "history_info over {n} files: {:.0} ms (changes {})",
                t.elapsed().as_secs_f64() * 1e3,
                i.commits
            );
        }
    }
}
