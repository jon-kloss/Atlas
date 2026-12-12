//! Schema version 2: the statements of SDD 18.4 plus the parse cache table.

/// The schema version written to `meta` on create.
/// Version 2 added `parse_cache` (story #80); a version 1 store is rebuilt,
/// not migrated.
pub const SCHEMA_VERSION: u32 = 2;

/// `meta` keys.
pub mod meta_key {
    pub const SCHEMA_VERSION: &str = "schema_version";
    pub const ATLAS_VERSION: &str = "atlas_version";
    pub const REPO_ID: &str = "repo_id";
    pub const LAST_INDEXED_COMMIT: &str = "last_indexed_commit";
    pub const ROOT: &str = "root";
}

/// The tables of SDD 18.4 except `text_index`, plus three additive indexes.
/// `text_index` is a contentless FTS5 table created by its own story
/// (decision 0029).
pub const DDL: &str = "
CREATE TABLE meta    (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE node (
  id           INTEGER PRIMARY KEY,
  parent       INTEGER,
  kind         INTEGER,
  subkind      INTEGER,
  name         TEXT,
  path         TEXT,
  file         INTEGER,
  start_line   INTEGER,
  end_line     INTEGER,
  lang         INTEGER,
  flags        INTEGER,
  content_hash BLOB
);
CREATE TABLE alias   (old_path TEXT PRIMARY KEY, node INTEGER);
CREATE TABLE edge (
  src INTEGER, dst INTEGER, kind INTEGER,
  confidence INTEGER, count INTEGER,
  PRIMARY KEY (src, dst, kind)
) WITHOUT ROWID;
CREATE TABLE edge_site (src INTEGER, dst INTEGER, kind INTEGER, file INTEGER, line INTEGER);
CREATE TABLE metric  (node INTEGER, key INTEGER, value REAL, PRIMARY KEY (node, key)) WITHOUT ROWID;
CREATE TABLE marker  (node INTEGER, kind INTEGER, line INTEGER, confidence INTEGER);
CREATE TABLE history (file INTEGER, commit_time INTEGER, author INTEGER, added INTEGER, removed INTEGER);
CREATE TABLE plot    (node INTEGER PRIMARY KEY, col INTEGER, row INTEGER, bucket INTEGER);
CREATE TABLE summary (node INTEGER, depth INTEGER, content_hash BLOB, body TEXT, PRIMARY KEY (node, depth));
CREATE TABLE note    (id INTEGER PRIMARY KEY, node INTEGER, start_line INTEGER, end_line INTEGER, body TEXT, shared INTEGER);
CREATE TABLE visit   (node INTEGER PRIMARY KEY, first_seen INTEGER);
-- Parse cache (SDD 18.2, story #80): opaque payloads keyed by the BLAKE3 of
-- the file and its language; `fingerprint` says which queries and grammars
-- produced it. Only atlas-index knows what the payload holds.
CREATE TABLE parse_cache (
  content_hash BLOB, lang INTEGER, fingerprint INTEGER, payload BLOB, last_used INTEGER,
  PRIMARY KEY (content_hash, lang)
) WITHOUT ROWID;
CREATE INDEX node_parent ON node(parent);
CREATE INDEX node_path ON node(path);
CREATE INDEX node_file ON node(file);
";
