"""Query-time cost of the index-size savings (spike #376).

Usage: python3 -I queries.py <index.sqlite> <scratch dir> [samples]

Works on vacuumed scratch copies; the store is only read. Each lookup runs
`samples` times (default 300) with random keys from the store, warm page
cache, through Python's sqlite3 (so each figure includes about 2 to 5 us of
Python call overhead). Prints the median and p95 in microseconds and the
query plan's first line.
"""

import os
import random
import sqlite3
import statistics
import sys
import time

DB, SCRATCH = sys.argv[1], sys.argv[2]
N = int(sys.argv[3]) if len(sys.argv) > 3 else 300
os.makedirs(SCRATCH, exist_ok=True)
random.seed(376)


def copy(name, sql=""):
    dst = os.path.join(SCRATCH, name + ".sqlite")
    if os.path.exists(dst):
        os.remove(dst)
    s = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    s.execute("VACUUM INTO ?", (dst,))
    s.close()
    c = sqlite3.connect(dst, isolation_level=None)
    c.executescript(sql)
    c.execute("ANALYZE")
    return c


def bench(c, label, sql, keys):
    plan = c.execute("EXPLAIN QUERY PLAN " + sql, keys[0]).fetchall()
    for k in keys[:20]:  # warm
        c.execute(sql, k).fetchall()
    t = []
    for k in keys:
        a = time.perf_counter()
        c.execute(sql, k).fetchall()
        t.append((time.perf_counter() - a) * 1e6)
    t.sort()
    p95 = t[int(len(t) * 0.95) - 1]
    print(f"{label:46} median {statistics.median(t):10.1f} us  p95 {p95:10.1f} us  plan: {plan[0][-1]}", flush=True)


base = copy("q_base")
files = [r[0] for r in base.execute("SELECT path FROM node WHERE kind = 3")]
parents = [r[0] for r in base.execute("SELECT DISTINCT parent FROM node WHERE parent IS NOT NULL")]
dsts = [r[0] for r in base.execute("SELECT DISTINCT dst FROM edge")]
syms = [r[0] for r in base.execute("SELECT id FROM node WHERE kind = 4")]
pick = lambda xs: [(x,) for x in random.choices(xs, k=N)] if xs else []

print(f"store {DB}: {len(files)} files, {len(syms)} symbols, {len(dsts)} edge targets")

by_path = "SELECT * FROM node WHERE path = ?1 AND kind = 3 ORDER BY id LIMIT 1"
by_path_partial = "SELECT * FROM node WHERE path = ?1 AND kind = 3 AND kind != 4 ORDER BY id LIMIT 1"
children = "SELECT * FROM node WHERE parent = ?1 ORDER BY id"
edges_to = "SELECT src, dst, kind, confidence, count FROM edge WHERE dst = ?1 ORDER BY src, kind"

keys_path = pick(files)
bench(base, "node_by_path, node_path index", by_path, keys_path)
bench(base, "children, node_parent index", children, pick(parents))
if dsts:
    bench(base, "edges_to, edge_dst index", edges_to, pick(dsts))
bench(base, "symbol row with its own path", "SELECT * FROM node WHERE id = ?1", pick(syms))

c = copy("q_partial", "DROP INDEX node_path; CREATE INDEX node_path ON node(path) WHERE kind != 4;")
bench(c, "node_by_path, partial index (query adds kind!=4)", by_path_partial, keys_path)
c.close()

c = copy("q_noidx", "DROP INDEX node_path; DROP INDEX node_parent; DROP INDEX edge_dst;")
bench(c, "node_by_path, no index (scan)", by_path, keys_path[: max(20, N // 10)])
bench(c, "children, no index (scan)", children, pick(parents)[: max(20, N // 10)])
if dsts:
    bench(c, "edges_to, no index (scan)", edges_to, pick(dsts)[: max(20, N // 10)])
c.close()

c = copy("q_pathnull", "UPDATE node SET path = NULL WHERE kind = 4;")
bench(
    c,
    "symbol row, path from its file node",
    "SELECT n.*, f.path FROM node n LEFT JOIN node f ON f.id = n.file WHERE n.id = ?1",
    pick(syms),
)
c.close()

# Whole-table reads, as the in-memory graph load does them.
def full(c, label, sql, reps=5):
    c.execute(sql).fetchall()
    t = []
    for _ in range(reps):
        a = time.perf_counter()
        n = len(c.execute(sql).fetchall())
        t.append((time.perf_counter() - a) * 1e3)
    print(f"{label:46} median {statistics.median(t):10.1f} ms  rows {n}", flush=True)


full(base, "load edges, 64-bit ids", "SELECT src, dst, kind, confidence, count FROM edge ORDER BY src")
full(base, "load nodes, 64-bit ids", "SELECT id, parent, kind, file, start_line, end_line FROM node ORDER BY id")
base.close()

c = copy(
    "q_dense",
    """
    CREATE TEMP TABLE m (hash INTEGER PRIMARY KEY, nid INTEGER NOT NULL);
    INSERT INTO m SELECT id, row_number() OVER (ORDER BY coalesce(file, id), kind, start_line, id) FROM node;
    CREATE TABLE node2 (id INTEGER PRIMARY KEY, hash INTEGER NOT NULL, parent INTEGER, kind INTEGER,
      file INTEGER, start_line INTEGER, end_line INTEGER);
    INSERT INTO node2 SELECT (SELECT nid FROM m WHERE hash = n.id), n.id, (SELECT nid FROM m WHERE hash = n.parent),
      kind, (SELECT nid FROM m WHERE hash = n.file), start_line, end_line FROM node n;
    CREATE UNIQUE INDEX node2_hash ON node2(hash);
    CREATE TABLE edge2 (src INTEGER, dst INTEGER, kind INTEGER, confidence INTEGER, count INTEGER,
      PRIMARY KEY (src, dst, kind)) WITHOUT ROWID;
    INSERT INTO edge2 SELECT coalesce((SELECT nid FROM m WHERE hash = src), src),
      coalesce((SELECT nid FROM m WHERE hash = dst), dst), kind, confidence, count FROM edge;
    """,
)
full(c, "load edges, dense ids", "SELECT src, dst, kind, confidence, count FROM edge2 ORDER BY src")
full(
    c,
    "load edges, dense ids mapped back to 64-bit",
    "SELECT a.hash, b.hash, e.kind, e.confidence, e.count FROM edge2 e JOIN node2 a ON a.id = e.src "
    "LEFT JOIN node2 b ON b.id = e.dst ORDER BY e.src",
)
full(c, "load nodes, dense ids with 64-bit hash", "SELECT id, hash, parent, kind, file, start_line, end_line FROM node2 ORDER BY id")
bench(c, "64-bit id to dense id", "SELECT id FROM node2 WHERE hash = ?1", [(h,) for h in random.choices(syms, k=N)])
c.close()

for f in os.listdir(SCRATCH):
    if f.startswith("q_"):
        os.remove(os.path.join(SCRATCH, f))
