"""Per-table and per-index size of an Atlas store, from SQLite's dbstat.

Usage: python3 -I breakdown.py <index.sqlite> [<source bytes>]
Opens the store read-only. Prints name, kind, rows, pages, bytes on disk,
payload bytes and the share of source when source bytes are given.
"""
import sqlite3, sys

db = sys.argv[1]
src = int(sys.argv[2]) if len(sys.argv) > 2 else None
c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
page = c.execute("pragma page_size").fetchone()[0]
pages = c.execute("pragma page_count").fetchone()[0]
free = c.execute("pragma freelist_count").fetchone()[0]
kinds = dict(c.execute("select name, type from sqlite_schema"))
rows = c.execute(
    "select name, count(*), sum(pgsize), sum(payload), sum(unused) from dbstat group by name order by 3 desc"
).fetchall()
def rowcount(name):
    try:
        if kinds.get(name) == "table":
            return c.execute(f'select count(*) from "{name}"').fetchone()[0]
        if kinds.get(name) == "index":
            t = c.execute("select tbl_name from sqlite_schema where name=?", (name,)).fetchone()[0]
            return c.execute(f'select count(*) from "{t}"').fetchone()[0]
    except sqlite3.Error:
        return None
total = page * pages
print(f"file {total} bytes, page {page}, pages {pages}, free pages {free}")
print(f"{'name':28} {'kind':6} {'rows':>9} {'pages':>7} {'bytes':>11} {'payload':>11} {'B/row':>7} {'%src':>7}")
for name, n, size, payload, unused in rows:
    r = rowcount(name)
    per = f"{size / r:.1f}" if r else ""
    pct = f"{size / src * 100:.2f}" if src else ""
    print(f"{name:28} {kinds.get(name, '-')[:6]:6} {r if r is not None else '':>9} {n:>7} {size:>11} {payload:>11} {per:>7} {pct:>7}")
