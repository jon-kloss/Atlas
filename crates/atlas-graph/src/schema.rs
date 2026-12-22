//! Schema version 7: the statements of SDD 18.4 plus the parse cache table and
//! the additions for links, history and search (stories #296, #315), with
//! node numbers in place of 64-bit ids in every table (story #385).
//!
//! **Node numbers** (story #385, docs/research/index-size.md package D).
//! `node.id` is a number local to one store, given in insertion order
//! (`AUTOINCREMENT`: a number is never given twice, so a stale reference can
//! never name a later node). The 64-bit [`atlas_core::NodeId`] is kept once,
//! in `node.hash`; every other column that names a node (`parent`, `file`,
//! `alias.node`, `edge`, `edge_site`, `ref_name.file`, `metric.node`,
//! `history.file`, `blame.file`, `plot.node`, ...) and the rowid of
//! `text_index` hold the number. Numbers never leave the store: the typed
//! API takes and gives `NodeId`s, and the lock file, the API and snapshots
//! keep using them. A symbol's `path` is NULL when it equals its file's
//! path, and is read from the file's row.

/// The schema version written to `meta` on create.
/// Version 2 added `parse_cache` (story #80). Version 3 added the edge and
/// site indexes, `ref_name`, `author`, `blame`, the `history` index and
/// `text_index` (story #296). Version 4 added `text_row` (story #315).
/// Version 5 numbered nodes 1..N, kept the 64-bit id in `node.hash`, made
/// the `text_index` rowid the node number (so `text_row` went), dropped
/// `node_parent`, limited `node_path` to non-symbols and stored a symbol's
/// path only when it differs from its file's (story #385).
/// Version 6 added call_site, call_dst and call_revision (#645, Q63).
/// Version 7 adds error_fact for local error evidence (#723).
/// An index written by another version is rebuilt, not migrated (SDD 18.4).
pub const SCHEMA_VERSION: u32 = 7;

/// `meta` keys.
pub mod meta_key {
    pub const SCHEMA_VERSION: &str = "schema_version";
    pub const ATLAS_VERSION: &str = "atlas_version";
    pub const REPO_ID: &str = "repo_id";
    pub const LAST_INDEXED_COMMIT: &str = "last_indexed_commit";
    pub const ROOT: &str = "root";
    /// `1` while `text_index` holds the words of every parsed file (story
    /// #315); absent when the last cold index ran without it.
    pub const TEXT_INDEX: &str = "text_index";
    /// `none` when the folder has no git history to read (SDD 21), else
    /// `walked` (story #314).
    pub const HISTORY_STATE: &str = "history_state";
    /// The commit (40 hex) the stored history was walked at.
    pub const HISTORY_HEAD: &str = "history_head";
    /// `1` for a complete history, `0` for a shallow or partial one.
    pub const HISTORY_COMPLETE: &str = "history_complete";
    /// The oldest committer time seen, seconds since the epoch.
    pub const HISTORY_OLDEST_TIME: &str = "history_oldest_time";
    /// The number of file nodes the stored history was matched against.
    pub const HISTORY_FILES: &str = "history_files";
    /// `1` when every blameable file has blame rows, `0` after a cancelled
    /// or partial blame.
    pub const BLAME_COMPLETE: &str = "blame_complete";
    /// `1` once a node was deleted and rows naming it may remain, until
    /// `WriteTx::delete_orphans` sweeps them (story #385).
    pub const ORPHANS: &str = "orphans";
}

/// The tables of SDD 18.4, with `text_index` in the layout of decision 0029,
/// plus the additions marked in the statements. Additions to SDD 18.4 are
/// recorded here and in the pull request that made them (decision 0028).
pub const DDL: &str = "
CREATE TABLE meta    (key TEXT PRIMARY KEY, value TEXT);
-- `id` is the store's node number, `hash` the 64-bit NodeId (story #385).
CREATE TABLE node (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  hash         INTEGER NOT NULL,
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
-- One row per place an edge is written. SDD 18.4 columns; WITHOUT ROWID keyed
-- by file first, so a file's sites are one range (story #296: 35.7 bytes per
-- row against 55.8 for a rowid table with an index on file, 1,000,000 rows).
-- An edge written by the resolver is owned by the one file its sites are in.
CREATE TABLE edge_site (
  src INTEGER, dst INTEGER, kind INTEGER, file INTEGER, line INTEGER,
  PRIMARY KEY (file, line, src, dst, kind)
) WITHOUT ROWID;
-- Calls only (#645). Keep edge_site and its distinct-line totals unchanged.
-- line 0 and byte_col -1 mean unknown. Byte 0 is the first byte of a line.
-- One hash per calling file guards the interval between parse and relink.
CREATE TABLE call_revision (file INTEGER PRIMARY KEY, content_hash BLOB);
CREATE TABLE call_site (
  file INTEGER, src INTEGER, line INTEGER, byte_col INTEGER, dst INTEGER,
  -- Only ambiguous SCIP calls have a different legacy edge source.
  confidence INTEGER NOT NULL, projected_src INTEGER,
  PRIMARY KEY (file, src, line, byte_col, dst)
) WITHOUT ROWID;
CREATE INDEX call_dst ON call_site(dst);
-- Reverse index from a referenced name to the files that name it (SDD 18.2
-- 'A reverse index from name to referrers'; not in 18.4, open question Q4).
-- `name` is atlas_core::refs::name_key bit-cast to i64.
CREATE TABLE ref_name (name INTEGER, file INTEGER, PRIMARY KEY (name, file)) WITHOUT ROWID;
CREATE TABLE metric  (node INTEGER, key INTEGER, value REAL, PRIMARY KEY (node, key)) WITHOUT ROWID;
CREATE TABLE marker  (node INTEGER, kind INTEGER, line INTEGER, confidence INTEGER);
-- Local error evidence (SDD 8.1, #723). A concise arrow can both reject
-- and return at one site. Handler sites are offsets in the same file.
CREATE TABLE error_fact (
  file INTEGER, site INTEGER, kind INTEGER, symbol INTEGER, function_start INTEGER,
  line INTEGER, evidence_start INTEGER, evidence_end INTEGER, handler INTEGER,
  PRIMARY KEY (file, site, kind)
) WITHOUT ROWID;
CREATE TABLE history (file INTEGER, commit_time INTEGER, author INTEGER, added INTEGER, removed INTEGER);
-- Authors named by `history.author` and `blame.author` (not in SDD 18.4,
-- open question Q18). Emails as git has them, in the user-only cache (SDD 20).
CREATE TABLE author  (id INTEGER PRIMARY KEY, name TEXT, email TEXT);
-- Lines per author per file from blame (not in SDD 18.4, open question Q18).
CREATE TABLE blame   (file INTEGER, author INTEGER, lines INTEGER, PRIMARY KEY (file, author)) WITHOUT ROWID;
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
CREATE UNIQUE INDEX node_hash ON node(hash);
-- Symbols are left out: most have no path of their own (story #385). A
-- query must say `kind != 4` to use it.
CREATE INDEX node_path ON node(path) WHERE kind != 4;
CREATE INDEX node_file ON node(file);
-- Inbound edge lookups: the primary key covers only src first (story #296).
CREATE INDEX edge_dst ON edge(dst);
-- A file's rows of the name index, for replacing them (story #296).
CREATE INDEX ref_name_file ON ref_name(file);
-- A file's history in time order (story #296).
CREATE INDEX history_file ON history(file, commit_time);
-- Full-text index (decision 0029, docs/research/llm-context.md 5.3): contentless,
-- one row per symbol and per file, one column each for identifiers, comments
-- and strings. SDD 18.4 still shows `fts5(path, body)`. Needs SQLite 3.43 or
-- later. The rowid is the node number (story #385): FTS5 stores each
-- posting's rowid as a delta from the one before, so dense numbers cost one
-- to three bytes a posting where random 64-bit ids cost about nine.
CREATE VIRTUAL TABLE text_index USING fts5(
  ident, comment, string,
  content='', contentless_delete=1, detail=column, tokenize='unicode61'
);
";
