"""Prototype index-size savings on scratch copies of an Atlas store (spike #376).

Usage:
  python savings.py <index.sqlite> <source bytes> <scratch dir> [--only NAME,...]

Needs SQLite 3.43 or later with FTS5 and dbstat, and the `zstandard` and `lz4`
Python packages for the parse cache rows (skipped when missing). The store is
only read; every experiment works on its own copy in <scratch dir>, which is
emptied as it goes. Every size is the file size after VACUUM, so experiments
compare packed B-trees with packed B-trees; the as-written size is printed
first. Prints one line per experiment: bytes, saving against the vacuumed
baseline, both as a share of source, and timings where the experiment has a
query or decode cost.
"""

import os
import shutil
import sqlite3
import sys
import time

DB, SRC, SCRATCH = sys.argv[1], int(sys.argv[2]), sys.argv[3]
ONLY = None
if "--only" in sys.argv:
    ONLY = set(sys.argv[sys.argv.index("--only") + 1].split(","))
os.makedirs(SCRATCH, exist_ok=True)

SYMBOL = 4  # NodeKind::Symbol; unit 1, module 2, file 3


def size(path):
    return os.path.getsize(path)


def pct(b):
    return b / SRC * 100


def copy_base(name):
    """A vacuumed copy in rollback-journal mode, so page_size can change."""
    dst = os.path.join(SCRATCH, name + ".sqlite")
    for ext in ("", "-wal", "-shm", "-journal"):
        if os.path.exists(dst + ext):
            os.remove(dst + ext)
    src = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    src.execute("VACUUM INTO ?", (dst,))
    src.close()
    c = sqlite3.connect(dst, isolation_level=None)
    c.execute("PRAGMA journal_mode=DELETE")
    return dst, c


def vacuum(c, dst):
    c.execute("VACUUM")
    return size(dst)


def per_name(c):
    return dict(c.execute("SELECT name, sum(pgsize) FROM dbstat GROUP BY name"))


def timeit(f, n=1):
    t = time.perf_counter()
    for _ in range(n):
        r = f()
    return (time.perf_counter() - t) / n * 1e3, r


RESULTS = []


def report(name, b, base, note=""):
    RESULTS.append((name, b, base - b, note))
    print(
        f"{name:34} {b:>12} {pct(b):7.2f}%  saves {base - b:>11} {pct(base - b):7.2f}%  {note}",
        flush=True,
    )


def wanted(name):
    return ONLY is None or name in ONLY


# --------------------------------------------------------------- baseline
asw = size(DB)
print(f"store as written: {asw} bytes, {pct(asw):.2f}% of {SRC} source bytes")
dst, c = copy_base("base")
BASE = vacuum(c, dst)
names = per_name(c)
c.close()
print(f"vacuumed baseline: {BASE} bytes, {pct(BASE):.2f}% (VACUUM alone saves {asw - BASE}, {pct(asw - BASE):.2f}%)")
print()


def experiment(name, sql_or_fn, note=""):
    if not wanted(name):
        return None
    dst, c = copy_base(name)
    t = time.perf_counter()
    extra = sql_or_fn(c) if callable(sql_or_fn) else c.executescript(sql_or_fn)
    ms = (time.perf_counter() - t) * 1e3
    b = vacuum(c, dst)
    if isinstance(extra, str):
        note = (note + " " + extra).strip()
    report(name, b, BASE, (note + f" [apply {ms:.0f} ms]").strip())
    c.close()
    if not os.environ.get("ATLAS_KEEP"):  # keep the copy for breakdown.py
        os.remove(dst)
    return b


# --------------------------------------------------------------- page size
for ps in (1024, 8192, 16384, 65536):
    experiment(f"page_size_{ps}", f"PRAGMA page_size={ps};")

# --------------------------------------------------------------- indexes
experiment("drop_node_path", "DROP INDEX node_path;")
experiment("drop_node_parent", "DROP INDEX node_parent;")
experiment("drop_edge_dst", "DROP INDEX edge_dst;")
experiment("drop_text_row_node", "DROP INDEX text_row_node;")
experiment(
    "partial_node_path_no_symbols",
    f"DROP INDEX node_path; CREATE INDEX node_path ON node(path) WHERE kind != {SYMBOL};",
)
experiment(
    "symbol_path_null",
    f"UPDATE node SET path = NULL WHERE kind = {SYMBOL};",
    "symbols take the path of their file node",
)

# --------------------------------------------------------------- edge sites
def site_kinds(c):
    return [k for (k,) in c.execute("SELECT DISTINCT kind FROM edge_site ORDER BY kind")]


experiment("drop_edge_site", "DELETE FROM edge_site;", "sites re-derived from the parse cache on demand")
experiment(
    "sites_calls_imports_only",
    "DELETE FROM edge_site WHERE kind NOT IN (0, 1);",
    "UsesType and Inherits sites dropped",
)
experiment(
    "sites_first_per_edge_per_file",
    "DELETE FROM edge_site WHERE (file, line, src, dst, kind) NOT IN "
    "(SELECT file, min(line), src, dst, kind FROM edge_site GROUP BY file, src, dst, kind);",
    "one site per edge per file, edge.count keeps the total",
)

experiment(
    "content_hash_16_bytes",
    "UPDATE node SET content_hash = substr(content_hash, 1, 16) WHERE content_hash IS NOT NULL;",
    "file hash truncated to 128 bits",
)

# --------------------------------------------------------------- ref_name
def ref_name_blob(c):
    import struct

    by_file = {}
    for name, f in c.execute("SELECT name, file FROM ref_name ORDER BY file, name"):
        by_file.setdefault(f, []).append(name)
    c.executescript("DROP TABLE ref_name; CREATE TABLE ref_name (file INTEGER PRIMARY KEY, names BLOB);")
    c.executemany(
        "INSERT INTO ref_name VALUES (?, ?)",
        ((f, struct.pack(f"<{len(v)}q", *v)) for f, v in by_file.items()),
    )
    return "one row per file, 8-byte keys packed; reverse map built in memory"


experiment("ref_name_blob_per_file", ref_name_blob)
experiment(
    "ref_name_32bit_keys",
    "CREATE TABLE r2 (name INTEGER, file INTEGER, PRIMARY KEY (name, file)) WITHOUT ROWID;"
    "INSERT OR IGNORE INTO r2 SELECT name & 4294967295, file FROM ref_name;"
    "DROP TABLE ref_name; ALTER TABLE r2 RENAME TO ref_name; CREATE INDEX ref_name_file ON ref_name(file);",
    "name key truncated to 32 bits (a false hit re-resolves one more file)",
)

# --------------------------------------------------------------- dense ids
def dense_ids(c, drop_text_row=False):
    """Number nodes 1..N (files and their symbols together) and rewrite every
    column that holds a node id. Keeps the 64-bit id as `hash` with a unique
    index, the way a stable-id lookup would still need it."""
    c.executescript(
        """
        CREATE TEMP TABLE m (hash INTEGER PRIMARY KEY, nid INTEGER NOT NULL);
        INSERT INTO m SELECT id, row_number() OVER (ORDER BY coalesce(file, id), kind, start_line, id) FROM node;
        CREATE TABLE node2 (
          id INTEGER PRIMARY KEY, hash INTEGER NOT NULL, parent INTEGER, kind INTEGER, subkind INTEGER,
          name TEXT, path TEXT, file INTEGER, start_line INTEGER, end_line INTEGER, lang INTEGER,
          flags INTEGER, content_hash BLOB);
        INSERT INTO node2 SELECT (SELECT nid FROM m WHERE hash = n.id), n.id,
          (SELECT nid FROM m WHERE hash = n.parent), kind, subkind, name, path,
          (SELECT nid FROM m WHERE hash = n.file), start_line, end_line, lang, flags, content_hash
          FROM node n;
        DROP TABLE node; ALTER TABLE node2 RENAME TO node;
        CREATE UNIQUE INDEX node_hash ON node(hash);
        CREATE INDEX node_parent ON node(parent);
        CREATE INDEX node_path ON node(path);
        CREATE INDEX node_file ON node(file);
        CREATE TABLE edge2 (src INTEGER, dst INTEGER, kind INTEGER, confidence INTEGER, count INTEGER,
          PRIMARY KEY (src, dst, kind)) WITHOUT ROWID;
        INSERT INTO edge2 SELECT coalesce((SELECT nid FROM m WHERE hash = src), src),
          coalesce((SELECT nid FROM m WHERE hash = dst), dst), kind, confidence, count FROM edge;
        DROP TABLE edge; ALTER TABLE edge2 RENAME TO edge; CREATE INDEX edge_dst ON edge(dst);
        CREATE TABLE es2 (src INTEGER, dst INTEGER, kind INTEGER, file INTEGER, line INTEGER,
          PRIMARY KEY (file, line, src, dst, kind)) WITHOUT ROWID;
        INSERT OR IGNORE INTO es2 SELECT coalesce((SELECT nid FROM m WHERE hash = src), src),
          coalesce((SELECT nid FROM m WHERE hash = dst), dst), kind,
          coalesce((SELECT nid FROM m WHERE hash = file), file), line FROM edge_site;
        DROP TABLE edge_site; ALTER TABLE es2 RENAME TO edge_site;
        CREATE TABLE rn2 (name INTEGER, file INTEGER, PRIMARY KEY (name, file)) WITHOUT ROWID;
        INSERT OR IGNORE INTO rn2 SELECT name, coalesce((SELECT nid FROM m WHERE hash = file), file) FROM ref_name;
        DROP TABLE ref_name; ALTER TABLE rn2 RENAME TO ref_name; CREATE INDEX ref_name_file ON ref_name(file);
        CREATE TABLE metric2 (node INTEGER, key INTEGER, value REAL, PRIMARY KEY (node, key)) WITHOUT ROWID;
        INSERT INTO metric2 SELECT (SELECT nid FROM m WHERE hash = node), key, value FROM metric;
        DROP TABLE metric; ALTER TABLE metric2 RENAME TO metric;
        UPDATE text_row SET node = (SELECT nid FROM m WHERE hash = node);
        """
    )
    if drop_text_row:
        return rebuild_fts(c, rowid_map="SELECT id, node FROM text_row") + " text_row dropped, FTS rowid = node id"
    return ""


experiment("dense_node_ids", dense_ids, "1..N node numbers in every id column, 64-bit id kept once")

# --------------------------------------------------------------- full-text index
def fts_terms(c):
    """(rowid, column, terms) from the contentless detail=column index."""
    c.execute("CREATE VIRTUAL TABLE temp.v USING fts5vocab(main, text_index, instance)")
    docs = {}
    for term, doc, col in c.execute("SELECT term, doc, col FROM temp.v"):
        docs.setdefault(doc, {"ident": [], "comment": [], "string": []})[col].append(term)
    c.execute("DROP TABLE temp.v")
    return docs


def rebuild_fts(c, options="detail=column", contentless_delete=True, rowid_map=None):
    docs = fts_terms(c)
    remap = dict(c.execute(rowid_map)) if rowid_map else None
    c.execute("DROP TABLE text_index")
    cd = "contentless_delete=1, " if contentless_delete else ""
    c.execute(
        f"CREATE VIRTUAL TABLE text_index USING fts5(ident, comment, string, content='', {cd}{options}, tokenize='unicode61')"
    )
    rows = sorted((remap[d] if remap else d, v) for d, v in docs.items())
    c.executemany(
        "INSERT INTO text_index(rowid, ident, comment, string) VALUES (?, ?, ?, ?)",
        ((d, " ".join(v["ident"]), " ".join(v["comment"]), " ".join(v["string"])) for d, v in rows),
    )
    c.execute("INSERT INTO text_index(text_index) VALUES ('optimize')")
    if remap:
        c.executescript("DROP INDEX text_row_node; DROP TABLE text_row;")
    return f"{len(docs)} rows"


experiment("fts_optimize", "INSERT INTO text_index(text_index) VALUES ('optimize');", "merge FTS5 segments")
experiment("fts_rebuild_control", lambda c: rebuild_fts(c), "same options, rebuilt in one pass")
experiment("fts_columnsize_0", lambda c: rebuild_fts(c, "detail=column, columnsize=0", contentless_delete=False))
experiment("fts_detail_none", lambda c: rebuild_fts(c, "detail=none"))
experiment("fts_detail_none_columnsize_0", lambda c: rebuild_fts(c, "detail=none, columnsize=0", contentless_delete=False))
experiment("fts_no_contentless_delete", lambda c: rebuild_fts(c, "detail=column", contentless_delete=False))
experiment(
    "dense_ids_fts_rowid_is_node",
    lambda c: dense_ids(c, drop_text_row=True),
    "dense ids, and text_row gone",
)
experiment("drop_text_index", "DROP TABLE text_index; DROP TABLE text_row;", "text index off")

# --------------------------------------------------------------- parse cache
def compress_cache(algo, level=None):
    def f(c):
        try:
            if algo == "zstd":
                import zstandard

                cz = zstandard.ZstdCompressor(level=level)
                dz = zstandard.ZstdDecompressor()
                comp, dec = cz.compress, dz.decompress
            elif algo == "lz4":
                import lz4.frame

                comp = lambda b: lz4.frame.compress(b, compression_level=level or 0)
                dec = lz4.frame.decompress
            else:
                import zlib

                comp, dec = (lambda b: zlib.compress(b, level)), zlib.decompress
        except ImportError:
            return "skipped: module missing"
        rows = c.execute("SELECT content_hash, lang, payload FROM parse_cache").fetchall()
        raw = sum(len(p) for _, _, p in rows)
        t = time.perf_counter()
        packed = [(comp(p), h, l) for h, l, p in rows]
        ct = (time.perf_counter() - t) * 1e3
        t = time.perf_counter()
        for p, _, _ in packed:
            dec(p)
        dt = (time.perf_counter() - t) * 1e3
        c.executemany("UPDATE parse_cache SET payload = ? WHERE content_hash = ? AND lang = ?", packed)
        z = sum(len(p) for p, _, _ in packed)
        return f"payload {raw} -> {z} ({z / raw:.2f}); compress {ct:.0f} ms, decompress {dt:.0f} ms all rows"

    return f


experiment("cache_lz4", compress_cache("lz4"))
experiment("cache_zstd_1", compress_cache("zstd", 1))
experiment("cache_zstd_3", compress_cache("zstd", 3))
experiment("cache_zstd_19", compress_cache("zstd", 19))
experiment("cache_zlib_6", compress_cache("zlib", 6))
experiment("drop_parse_cache", "DELETE FROM parse_cache;", "cache kept outside the index or not counted")

# --------------------------------------------------------------- packages
def package(steps):
    def f(c):
        notes = []
        for s in steps:
            r = s(c) if callable(s) else c.executescript(s)
            if isinstance(r, str) and r:
                notes.append(r)
        return "; ".join(notes)

    return f


SAFE = [
    "DROP INDEX node_path; CREATE INDEX node_path ON node(path) WHERE kind != 4;",
    "DROP INDEX node_parent;",
    "INSERT INTO text_index(text_index) VALUES ('optimize');",
]
experiment("package_A_indexes_optimize", package(SAFE))
experiment("package_B_A_plus_dense_ids", package([lambda c: dense_ids(c, drop_text_row=True)] + SAFE[:2]))
experiment(
    "package_C_B_plus_symbol_path_null",
    package([lambda c: dense_ids(c, drop_text_row=True)] + SAFE[:2] + ["UPDATE node SET path = NULL WHERE kind = 4;"]),
)
experiment(
    "package_D_C_plus_cache_zstd_3",
    package(
        [lambda c: dense_ids(c, drop_text_row=True)]
        + SAFE[:2]
        + ["UPDATE node SET path = NULL WHERE kind = 4;", compress_cache("zstd", 3)]
    ),
)
experiment(
    "package_E_D_plus_one_site_per_edge_file",
    package(
        [lambda c: dense_ids(c, drop_text_row=True)]
        + SAFE[:2]
        + [
            "UPDATE node SET path = NULL WHERE kind = 4;",
            compress_cache("zstd", 3),
            "DELETE FROM edge_site WHERE (file, line, src, dst, kind) NOT IN "
            "(SELECT file, min(line), src, dst, kind FROM edge_site GROUP BY file, src, dst, kind);",
        ]
    ),
)
experiment(
    "package_F_D_plus_page_8192",
    package(
        ["PRAGMA page_size=8192;", lambda c: dense_ids(c, drop_text_row=True)]
        + SAFE[:2]
        + ["UPDATE node SET path = NULL WHERE kind = 4;", compress_cache("zstd", 3)]
    ),
)
experiment(
    "package_G_C_plus_vacuum_no_cache",
    package(
        [lambda c: dense_ids(c, drop_text_row=True)]
        + SAFE[:2]
        + ["UPDATE node SET path = NULL WHERE kind = 4;", "DELETE FROM parse_cache;"]
    ),
    "package C with the parse cache outside the index",
)


# --------------------------------------------------------------- VACUUM time
def vacuum_time():
    if not wanted("vacuum_time"):
        return
    dst, c = copy_base("vt")
    c.close()
    shutil.copy(DB, dst)
    c = sqlite3.connect(dst, isolation_level=None)
    t = time.perf_counter()
    c.execute("VACUUM")
    print(f"{'vacuum_time':34} VACUUM of the store as written: {(time.perf_counter() - t) * 1e3:.0f} ms", flush=True)
    c.close()
    os.remove(dst)


vacuum_time()
