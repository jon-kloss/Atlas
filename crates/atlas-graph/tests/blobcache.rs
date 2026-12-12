//! The raw parse cache table.

use atlas_core::Lang;
use atlas_graph::Store;
use atlas_graph::blobcache::CacheRow;

fn row(hash: u8, lang: Lang, fp: u64, payload: &[u8]) -> CacheRow<'_> {
    CacheRow {
        content_hash: [hash; 32],
        lang,
        fingerprint: fp,
        payload,
    }
}

#[test]
fn put_get_and_fingerprint_miss() {
    let mut s = Store::in_memory().unwrap();
    s.write(|tx| {
        tx.cache_put_many(
            &[
                row(1, Lang::Rust, u64::MAX, b"abc"),
                row(1, Lang::Tsx, 5, b"x"),
            ],
            100,
        )
    })
    .unwrap();
    let h = [1u8; 32];
    assert_eq!(
        s.cache_get(&h, Lang::Rust, u64::MAX).unwrap().as_deref(),
        Some(&b"abc"[..])
    );
    assert_eq!(s.cache_get(&h, Lang::Rust, 7).unwrap(), None);
    assert_eq!(s.cache_get(&h, Lang::Python, 5).unwrap(), None);
    assert_eq!(s.cache_get(&[2; 32], Lang::Tsx, 5).unwrap(), None);
    assert_eq!(s.cache_entries().unwrap(), 2);
    // Another fingerprint overwrites the row.
    s.write(|tx| tx.cache_put_many(&[row(1, Lang::Rust, 9, b"new")], 100))
        .unwrap();
    assert_eq!(s.cache_get(&h, Lang::Rust, u64::MAX).unwrap(), None);
    assert_eq!(
        s.cache_get(&h, Lang::Rust, 9).unwrap().as_deref(),
        Some(&b"new"[..])
    );
    assert_eq!(s.cache_entries().unwrap(), 2);
    assert!(s.cache_bytes().unwrap() > 0);
}

#[test]
fn touch_and_prune() {
    let mut s = Store::in_memory().unwrap();
    s.write(|tx| {
        tx.cache_put_many(&[row(1, Lang::C, 1, b"a"), row(2, Lang::C, 1, b"b")], 10)?;
        tx.cache_touch(&[([2; 32], Lang::C)], 200_000)
    })
    .unwrap();
    let pruned = s.write(|tx| tx.cache_prune(30)).unwrap();
    assert_eq!(pruned, 1);
    assert_eq!(s.cache_get(&[1; 32], Lang::C, 1).unwrap(), None);
    assert!(s.cache_get(&[2; 32], Lang::C, 1).unwrap().is_some());
}

#[test]
fn file_path_and_used_bytes() {
    assert_eq!(Store::in_memory().unwrap().file_path(), None);
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.db");
    let s = Store::create(&p).unwrap();
    // macOS reports temp folders through their `/private` link.
    let got = s.file_path().unwrap();
    assert_eq!(got.canonicalize().unwrap(), p.canonicalize().unwrap());
    assert!(s.used_bytes().unwrap() > 0);
}
