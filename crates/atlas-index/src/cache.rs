//! The store-backed parse cache (SDD 18.2, story #80).
//!
//! Lookups go through one read-only connection to the store's own file (WAL
//! lets it read while the writer commits). New entries and the keys of hits
//! are queued here and written by the writer thread in the transaction of the
//! batch they belong to, so this type never writes. A store with no file (in
//! memory) has no reader: every lookup misses, writes still happen.
//!
//! Payloads are stored compressed with zstd at level 3 (story #385,
//! docs/research/index-size.md): 0.42 to 0.50 of their size on the dense test
//! repositories. A payload that does not decompress or decode is a miss.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_core::{Lang, Result};
use atlas_graph::Store;
use atlas_graph::blobcache::CacheRow;
use atlas_parse::{CacheKey, FileParse, ParseCache};

/// zstd level of stored payloads: level 19 saved about one point of source
/// more for 40 times the time (docs/research/index-size.md section 5).
pub const PAYLOAD_LEVEL: i32 = 3;

/// A parse as stored in the cache: encoded, then compressed.
pub(crate) fn encode_payload(value: &FileParse) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    value.encode(&mut bytes);
    zstd::bulk::compress(&bytes, PAYLOAD_LEVEL).ok()
}

/// A stored payload back to a parse; `None` (a miss) for one that does not
/// decompress or decode.
pub(crate) fn decode_payload(payload: &[u8]) -> Option<FileParse> {
    let bytes = zstd::stream::decode_all(payload).ok()?;
    FileParse::decode(&bytes)
}

/// Entries unused for this long are dropped when the cache is larger than
/// the node data (SDD is silent: assumption of story #80).
pub const MAX_IDLE_SECS: i64 = 30 * 24 * 60 * 60;

pub(crate) type Queued = Vec<(CacheKey, Vec<u8>)>;
pub(crate) type HitKeys = Vec<([u8; 32], Lang)>;

pub(crate) struct StoreCache {
    reader: Option<Mutex<Store>>,
    pending: Mutex<Queued>,
    hits: Mutex<HitKeys>,
}

impl StoreCache {
    /// A live link pass also stops while its cache reader waits for a lock.
    pub(crate) fn live(store: &Store, stop: &Arc<AtomicBool>) -> Self {
        Self::with_reader(store, Some(stop))
    }

    /// A cache over `store`'s file. A reader that cannot be opened only
    /// means every lookup misses.
    pub(crate) fn open(store: &Store) -> Self {
        Self::with_reader(store, None)
    }

    fn with_reader(store: &Store, stop: Option<&Arc<AtomicBool>>) -> Self {
        let reader = store
            .file_path()
            .and_then(|p| Store::open_read_only(&p).ok())
            .and_then(|mut reader| {
                if let Some(stop) = stop {
                    reader.cancel_on(Arc::clone(stop)).ok()?;
                } else {
                    let _ = reader
                        .raw_connection()
                        .busy_timeout(std::time::Duration::from_secs(5));
                }
                Some(Mutex::new(reader))
            });
        StoreCache {
            reader,
            pending: Mutex::new(Vec::new()),
            hits: Mutex::new(Vec::new()),
        }
    }

    /// Queued entries and hit keys, for the writer.
    pub(crate) fn drain(&self) -> (Queued, HitKeys) {
        let pending = self
            .pending
            .lock()
            .map(|mut m| std::mem::take(&mut *m))
            .unwrap_or_default();
        let hits = self
            .hits
            .lock()
            .map(|mut m| std::mem::take(&mut *m))
            .unwrap_or_default();
        (pending, hits)
    }
}

impl ParseCache for StoreCache {
    fn get(&self, key: &CacheKey) -> Option<FileParse> {
        let reader = self.reader.as_ref()?;
        let payload = reader
            .lock()
            .ok()?
            .cache_get(&key.content_hash, key.lang, key.fingerprint)
            .ok()??;
        // A payload that does not decode is a miss; the fresh parse then
        // overwrites it.
        let fp = decode_payload(&payload)?;
        if let Ok(mut h) = self.hits.lock() {
            h.push((key.content_hash, key.lang));
        }
        Some(fp)
    }

    fn put(&self, key: &CacheKey, value: &FileParse) {
        if !value.cacheable() {
            return;
        }
        let Some(bytes) = encode_payload(value) else {
            return;
        };
        if let Ok(mut p) = self.pending.lock() {
            p.push((*key, bytes));
        }
    }
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Write what `cache` queued, in the transaction of the caller.
pub(crate) fn flush(
    tx: &mut atlas_graph::WriteTx<'_>,
    pending: &[(CacheKey, Vec<u8>)],
    hits: &[([u8; 32], Lang)],
    now: i64,
) -> Result<()> {
    let rows: Vec<CacheRow<'_>> = pending
        .iter()
        .map(|(k, b)| CacheRow {
            content_hash: k.content_hash,
            lang: k.lang,
            fingerprint: k.fingerprint,
            payload: b,
        })
        .collect();
    tx.cache_put_many(&rows, now)?;
    tx.cache_touch(hits, now)
}

/// Drop entries unused for [`MAX_IDLE_SECS`] when the cache holds more than
/// the rest of the database. Returns how many were dropped.
pub(crate) fn prune(store: &mut Store, now: i64) -> Result<u64> {
    let cache = store.cache_bytes()?;
    if cache == 0 || cache <= store.used_bytes()?.saturating_sub(cache) {
        return Ok(0);
    }
    store.write(|tx| tx.cache_prune(now - MAX_IDLE_SECS))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(store: &mut Store, hash: u8, len: usize, at: i64) {
        let payload = vec![0u8; len];
        store
            .write(|tx| {
                tx.cache_put_many(
                    &[CacheRow {
                        content_hash: [hash; 32],
                        lang: Lang::Rust,
                        fingerprint: 1,
                        payload: &payload,
                    }],
                    at,
                )
            })
            .unwrap();
    }

    #[test]
    fn payloads_round_trip_compressed_and_bad_ones_miss() {
        let mut fp = FileParse::default();
        fp.lines.code = 12;
        let stored = encode_payload(&fp).unwrap();
        assert_eq!(&stored[..4], &[0x28, 0xb5, 0x2f, 0xfd], "zstd frame");
        assert_eq!(decode_payload(&stored), Some(fp.clone()));
        // An uncompressed payload (an older store) and junk are misses.
        let mut plain = Vec::new();
        fp.encode(&mut plain);
        assert_eq!(decode_payload(&plain), None);
        assert_eq!(decode_payload(&stored[..stored.len() - 1]), None);
        assert_eq!(decode_payload(&[]), None);
    }

    #[test]
    fn prunes_old_entries_only_when_the_cache_is_larger_than_the_rest() {
        let now = 10 * MAX_IDLE_SECS;
        let mut store = Store::in_memory().unwrap();
        put(&mut store, 1, 100, 0);
        // Small cache next to the schema pages: nothing goes.
        assert_eq!(prune(&mut store, now).unwrap(), 0);
        put(&mut store, 2, 2_000_000, 0);
        put(&mut store, 3, 2_000_000, now - 10);
        assert_eq!(prune(&mut store, now).unwrap(), 2);
        assert_eq!(store.cache_entries().unwrap(), 1);
        assert!(store.cache_get(&[3; 32], Lang::Rust, 1).unwrap().is_some());
    }
}
