//! What ranking reads from FTS5's own shadow tables (story #315), kept in
//! one place because their layout is FTS5's, not ours: the averages record
//! (row 1 of `text_index_data`: the row count, then the total words per
//! column) and `text_index_docsize` (one blob of words per column for each
//! row). Both are SQLite varints. A test checks the layout against rows of
//! known size; if a later SQLite changes it, these return `None` and the
//! query ranks without lengths instead of failing.

use atlas_core::Result;

use crate::db_err;
use crate::store::Store;

/// Rows of `text_index` and total words per column, from the averages
/// record. `None` when the table is empty or the record does not parse.
pub(crate) fn averages(store: &Store) -> Result<Option<(u64, [u64; 3])>> {
    let block: Option<Vec<u8>> = store
        .conn
        .prepare_cached("SELECT block FROM text_index_data WHERE id = 1")
        .and_then(|mut s| {
            let mut rows = s.query([])?;
            rows.next()?.map(|r| r.get(0)).transpose()
        })
        .map_err(db_err)?;
    Ok(block.as_deref().and_then(|b| {
        let mut at = 0;
        let n = varint(b, &mut at)?;
        let mut totals = [0u64; 3];
        for t in &mut totals {
            *t = varint(b, &mut at)?;
        }
        Some((n, totals))
    }))
}

/// Words per column of one row, from its `text_index_docsize` blob.
pub(crate) fn lengths(blob: &[u8]) -> Option<[u64; 3]> {
    let mut at = 0;
    let mut len = [0u64; 3];
    for l in &mut len {
        *l = varint(blob, &mut at)?;
    }
    (at == blob.len()).then_some(len)
}

/// An SQLite varint (big-endian, seven bits a byte, a ninth byte of eight).
fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for i in 0..9 {
        let x = *b.get(*at)?;
        *at += 1;
        if i == 8 {
            return Some((v << 8) | u64::from(x));
        }
        v = (v << 7) | u64::from(x & 0x7f);
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::NodeId;

    #[test]
    fn varints_decode() {
        let mut at = 0;
        assert_eq!(varint(&[0x64, 0x81, 0x48], &mut at), Some(100));
        assert_eq!(varint(&[0x64, 0x81, 0x48], &mut at), Some(200));
        assert_eq!(varint(&[0x81], &mut 0), None);
        assert_eq!(lengths(&[1, 2, 3]), Some([1, 2, 3]));
        assert_eq!(lengths(&[1, 2]), None);
    }

    /// The layout these readers rely on, against rows of known size.
    #[test]
    fn shadow_layout_matches_fts5() {
        let mut s = Store::in_memory().unwrap();
        let rows = [
            (NodeId(1), "a1 b1 c1", "d1", ""),
            (NodeId(2), "e1", "", "f1 g1 h1 i1"),
        ];
        let nodes: Vec<crate::NodeRow> = rows
            .iter()
            .map(|r| crate::NodeRow {
                id: r.0,
                parent: None,
                kind: atlas_core::NodeKind::File,
                subkind: atlas_core::Subkind(0),
                name: String::new(),
                path: atlas_core::RepoPath::try_from(format!("f{}", r.0.0).as_str()).unwrap(),
                file: None,
                start_line: 0,
                end_line: 0,
                lang: atlas_core::Lang::Rust,
                flags: atlas_core::NodeFlags::EMPTY,
                content_hash: None,
            })
            .collect();
        s.write(|tx| {
            tx.upsert_nodes(&nodes)?;
            tx.replace_text(&rows, &[])
        })
        .unwrap();
        assert_eq!(averages(&s).unwrap(), Some((2, [4, 1, 4])));
        let blobs: Vec<Vec<u8>> = s
            .conn
            .prepare("SELECT sz FROM text_index_docsize ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let got: Vec<_> = blobs.iter().map(|b| lengths(b)).collect();
        assert_eq!(got, [Some([3, 1, 0]), Some([1, 0, 4])]);
    }
}
