//! The full-text index's writes and ranked query (story #315).

use atlas_core::{Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::text::{Columns, TextQuery};
use atlas_graph::{NodeRow, Store};

const NEG: NodeId = NodeId(0xF000_0000_0000_0001);
const A: NodeId = NodeId(11);
const B: NodeId = NodeId(12);
const C: NodeId = NodeId(13);

/// A store with a file node for each row (text rows need their node
/// stored, story #385) and the rows.
fn store_with(rows: &[(NodeId, &str, &str, &str)]) -> Store {
    let mut s = Store::in_memory().unwrap();
    let nodes: Vec<NodeRow> = rows
        .iter()
        .map(|r| {
            let mut n = node(r.0, NodeKind::File, None);
            n.path = RepoPath::try_from(format!("f{:x}.rs", r.0.0).as_str()).unwrap();
            n
        })
        .collect();
    s.write(|tx| {
        tx.upsert_nodes(&nodes)?;
        tx.replace_text(rows, &[])
    })
    .unwrap();
    s
}

fn ids(s: &Store, text: &str) -> Vec<NodeId> {
    s.search_text(&TextQuery::new(text, 50))
        .unwrap()
        .into_iter()
        .map(|h| h.node)
        .collect()
}

fn filler() -> Vec<(NodeId, String)> {
    (100..160u64)
        .map(|i| (NodeId(i), format!("filler{i} common")))
        .collect()
}

#[test]
fn negative_rowids_round_trip() {
    assert!(NEG.as_i64() < 0);
    let s = store_with(&[(NEG, "parsejsonfile parse json file", "", "")]);
    assert_eq!(ids(&s, "json"), [NEG]);
    assert_eq!(ids(&s, "parseJsonFile"), [NEG]);
    assert_eq!(s.text_rows().unwrap(), 1);
}

#[test]
fn identifier_hits_rank_above_comment_and_string_hits() {
    let fill = filler();
    let mut rows: Vec<(NodeId, &str, &str, &str)> = fill
        .iter()
        .map(|(id, t)| (*id, t.as_str(), "", ""))
        .collect();
    rows.push((B, "other", "the database is opened here", ""));
    rows.push((A, "open database", "", ""));
    rows.push((C, "other", "", "database"));
    let s = store_with(&rows);
    let hits = s.search_text(&TextQuery::new("database", 10)).unwrap();
    let order: Vec<NodeId> = hits.iter().map(|h| h.node).collect();
    assert_eq!(order[0], A);
    assert_eq!(order.len(), 3);
    assert!(hits[0].score > hits[1].score);
    assert_eq!(hits[0].columns, Columns::IDENT);
    // Comment and string weigh the same; the shorter row wins.
    assert_eq!(order[1..], [C, B]);
}

#[test]
fn every_word_must_match_and_column_filters_apply() {
    let s = store_with(&[
        (A, "queryset filter", "", ""),
        (B, "queryset", "filter rows", ""),
        (C, "filter", "", ""),
    ]);
    let mut got = ids(&s, "queryset filter");
    got.sort();
    assert_eq!(got, [A, B]);
    let only_ident = s
        .search_text(&TextQuery {
            columns: Columns::IDENT,
            ..TextQuery::new("queryset filter", 10)
        })
        .unwrap();
    assert_eq!(only_ident.len(), 1);
    assert_eq!(only_ident[0].node, A);
    let b = s
        .search_text(&TextQuery::new("filter queryset", 10))
        .unwrap()
        .into_iter()
        .find(|h| h.node == B)
        .unwrap();
    assert_eq!(b.columns, Columns::IDENT.union(Columns::COMMENT));
}

#[test]
fn camel_case_query_matches_split_words() {
    let s = store_with(&[
        (A, "parsejsonfile parse json file", "", ""),
        (B, "parse", "", ""),
    ]);
    assert_eq!(ids(&s, "parseJson"), [A]);
    assert_eq!(ids(&s, "JSON_file"), [A]);
}

#[test]
fn replace_and_delete() {
    let mut s = store_with(&[(A, "alpha", "", ""), (B, "beta", "", "")]);
    s.write(|tx| tx.replace_text(&[(A, "gamma", "", "")], &[A]))
        .unwrap();
    assert!(ids(&s, "alpha").is_empty());
    assert_eq!(ids(&s, "gamma"), [A]);
    // Written again without its old row listed: replaced, not doubled.
    s.write(|tx| tx.replace_text(&[(A, "delta", "", "")], &[]))
        .unwrap();
    assert!(ids(&s, "gamma").is_empty());
    assert_eq!(ids(&s, "delta"), [A]);
    assert_eq!(s.text_rows().unwrap(), 2);
    s.write(|tx| tx.replace_text(&[(A, "gamma", "", "")], &[A]))
        .unwrap();
    s.write(|tx| tx.replace_text(&[], &[B, NodeId(999)]))
        .unwrap();
    assert!(ids(&s, "beta").is_empty());
    assert_eq!(s.text_rows().unwrap(), 1);
    s.write(|tx| tx.clear_text()).unwrap();
    assert_eq!(s.text_rows().unwrap(), 0);
    assert!(ids(&s, "gamma").is_empty());
}

fn node(id: NodeId, kind: NodeKind, file: Option<NodeId>) -> NodeRow {
    NodeRow {
        id,
        parent: file,
        kind,
        subkind: Subkind(0),
        name: format!("n{}", id.0),
        path: RepoPath::from_bytes("a.rs").unwrap(),
        file,
        start_line: 1,
        end_line: 1,
        lang: Lang::Rust,
        flags: NodeFlags::default(),
        content_hash: None,
    }
}

#[test]
fn deleting_a_files_rows_takes_its_symbols_rows() {
    let mut s = store_with(&[
        (A, "fileword", "", ""),
        (NEG, "symword", "", ""),
        (C, "keepword", "", ""),
    ]);
    s.write(|tx| {
        tx.upsert_nodes(&[
            node(A, NodeKind::File, Some(A)),
            node(NEG, NodeKind::Symbol, Some(A)),
            node(C, NodeKind::File, Some(C)),
        ])
    })
    .unwrap();
    s.write(|tx| tx.delete_text_of_files(&[A])).unwrap();
    assert!(ids(&s, "fileword").is_empty());
    assert!(ids(&s, "symword").is_empty());
    assert_eq!(ids(&s, "keepword"), [C]);
}

#[test]
fn hostile_queries_are_words_never_syntax() {
    let s = store_with(&[(A, "near or and not", "", ""), (B, "alpha", "", "")]);
    let huge = "x".repeat(1 << 20);
    for q in [
        "\"",
        "\"\"\"",
        "*",
        "alpha*",
        "NEAR(alpha beta)",
        "OR",
        "alpha OR beta",
        "AND",
        "NOT alpha",
        "{ident}: alpha",
        "ident:alpha",
        "a\0b",
        "\0",
        "^alpha",
        "-alpha",
        "+",
        "(",
        ")",
        "",
        "   ",
        "'",
        "\\",
        ";DROP TABLE node;--",
        huge.as_str(),
        "x\u{0301}y",
        "हिन्दी",
        "数据库",
        "\u{202e}",
        "\u{feff}alpha",
    ] {
        let hits = s.search_text(&TextQuery::new(q, 10));
        assert!(hits.is_ok(), "{q:.40}: {hits:?}");
    }
    // Operators are plain words: "OR" finds the row holding "or".
    assert_eq!(ids(&s, "OR"), [A]);
    assert_eq!(ids(&s, "NEAR or"), [A]);
    assert!(ids(&s, "alpha OR beta").is_empty());
    assert_eq!(ids(&s, "alpha*"), [B]);
    // "ident" is a word to find, not a column filter.
    assert!(ids(&s, "{ident}: alpha").is_empty());
    assert_eq!(ids(&s, "\u{feff}alpha"), [B]);
}

#[test]
fn hostile_rows_are_stored_as_text() {
    let s = store_with(&[(A, "\"x\" OR y*", "NEAR(a b)", "\0'; DROP TABLE node; --")]);
    assert_eq!(ids(&s, "drop table"), [A]);
    // The node table is still there, with its one row.
    assert_eq!(s.counts().unwrap().nodes, 1);
}

#[test]
fn empty_table_limit_zero_and_no_columns_give_nothing() {
    let s = Store::in_memory().unwrap();
    assert!(ids(&s, "alpha").is_empty());
    let s = store_with(&[(A, "alpha", "", "")]);
    assert!(
        s.search_text(&TextQuery::new("alpha", 0))
            .unwrap()
            .is_empty()
    );
    let q = TextQuery {
        columns: Columns::NONE,
        ..TextQuery::new("alpha", 5)
    };
    assert!(s.search_text(&q).unwrap().is_empty());
}

#[test]
fn optimize_keeps_results_and_order_is_stable() {
    let fill = filler();
    let rows: Vec<(NodeId, &str, &str, &str)> = fill
        .iter()
        .map(|(id, t)| (*id, t.as_str(), "common", ""))
        .collect();
    let mut s = store_with(&rows);
    let before = s.search_text(&TextQuery::new("common", 100)).unwrap();
    assert_eq!(before.len(), 60);
    // Equal scores: by node id.
    let order: Vec<i64> = before.iter().map(|h| h.node.as_i64()).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
    s.optimize_text().unwrap();
    assert_eq!(
        s.search_text(&TextQuery::new("common", 100)).unwrap(),
        before
    );
}

#[test]
fn prefixes_from_a_star_or_the_last_word() {
    let s = store_with(&[
        (A, "connection pool", "", ""),
        (B, "connect", "", ""),
        (C, "cone", "", ""),
    ]);
    let mut got = ids(&s, "connect*");
    got.sort();
    assert_eq!(got, [A, B]);
    assert!(ids(&s, "connect").contains(&B) && !ids(&s, "connect").contains(&A));
    let q = TextQuery {
        prefix_last: true,
        ..TextQuery::new("pool conn", 10)
    };
    let got: Vec<NodeId> = s.search_text(&q).unwrap().iter().map(|h| h.node).collect();
    assert_eq!(got, [A]);
    // A one-letter prefix is dropped like a one-letter word.
    assert!(ids(&s, "c*").is_empty());
}

#[test]
fn any_word_mode_ranks_rows_with_more_words_first() {
    let fill = filler();
    let mut rows: Vec<(NodeId, &str, &str, &str)> = fill
        .iter()
        .map(|(id, t)| (*id, t.as_str(), "", ""))
        .collect();
    rows.push((A, "sql query", "", ""));
    rows.push((B, "sql", "", ""));
    rows.push((C, "other", "a cursor", ""));
    let s = store_with(&rows);
    let q = TextQuery {
        any: true,
        ..TextQuery::new("sql query cursor", 10)
    };
    let hits = s.search_text(&q).unwrap();
    let got: Vec<NodeId> = hits.iter().map(|h| h.node).collect();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], A);
    assert_eq!(hits[2].columns, Columns::COMMENT);
    // Without `any`, every word is needed.
    assert!(ids(&s, "sql query cursor").is_empty());
}

/// The finding the ranking rests on: FTS5's `bm25()` scores every row of a
/// contentless `detail=column` table 0 with the bundled SQLite. If this
/// fails, FTS5 now ranks this table and `search_text` could use it.
#[test]
fn fts5_bm25_is_zero_on_this_table() {
    let fill = filler();
    let mut rows: Vec<(NodeId, &str, &str, &str)> = fill
        .iter()
        .map(|(id, t)| (*id, t.as_str(), "", ""))
        .collect();
    rows.push((A, "rare", "", ""));
    rows.push((B, "", "rare words here", ""));
    let s = store_with(&rows);
    let scores: Vec<f64> = s
        .raw_connection()
        .prepare(
            "SELECT bm25(text_index, 4.0, 1.0, 1.0) FROM text_index WHERE text_index MATCH 'rare'",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(scores.len(), 2);
    assert!(scores.iter().all(|x| *x == 0.0), "{scores:?}");
}

#[test]
fn accented_and_greek_words_match_and_rank() {
    let fill = filler();
    let mut rows: Vec<(NodeId, &str, &str, &str)> = fill
        .iter()
        .map(|(id, t)| (*id, t.as_str(), "", ""))
        .collect();
    // As the index writes them: lower-cased per character.
    let greek = atlas_core::text::lower("ΟΔΟΣ");
    rows.push((A, "café", "", ""));
    rows.push((B, greek.as_str(), "", ""));
    let s = store_with(&rows);
    let h = s.search_text(&TextQuery::new("CAFÉ", 5)).unwrap();
    assert_eq!(h.len(), 1);
    assert!(h[0].score.is_finite() && h[0].score > 0.0, "{h:?}");
    assert_eq!(ids(&s, "cafe"), [A]);
    assert_eq!(ids(&s, "ΟΔΟΣ"), [B]);
}
