// The mock search (#424) answers as Rust does: names at once, text and
// topics after the pause, a newer request making the older one cancelled.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockSearch, subsequence } from "./search.ts";
import { createMockBackend } from "./index.ts";
import { SMALL_NODES } from "./fixture.ts";
import { ApiFailure } from "../backend.ts";

const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;

test("subsequence gives UTF-16 offsets or null", () => {
  assert.deepEqual(subsequence("mr", "main.rs"), [0, 5]);
  assert.equal(subsequence("x", "main.rs"), null);
  assert.deepEqual(subsequence("", "a"), []);
});

test("names: files and symbols, a path query, HTML stays text", async () => {
  const s = createMockSearch(() => SMALL_NODES, () => true, 0);
  const a = await s.searchNames("main", 10);
  assert.equal(a.cancelled, false);
  assert.equal(a.hits[0].text, "main");
  assert.ok(a.hits.some((h) => h.kind === "file" && h.text === "main.rs"));
  const p = await s.searchNames("src/m", 10);
  assert.ok(p.hits.every((h) => h.kind === "file" && h.field === "path"));
  const html = await s.searchNames("<b>", 10);
  assert.equal(html.hits[0].text, "<b>not bold</b>.rs");
  const few = await s.searchNames("", 1);
  assert.equal(few.hits.length, 1);
  assert.equal(few.truncated, true);
  assert.ok(few.total > 1);
});

test("text and topics: a newer request cancels the older", async () => {
  const s = createMockSearch(() => SMALL_NODES, () => true, 20);
  const [old, now] = await Promise.all([s.searchText("main", 10), s.searchText("counter", 10)]);
  assert.equal(old.cancelled, true);
  assert.deepEqual(old.hits, []);
  assert.equal(now.cancelled, false);
  assert.ok(now.hits.length > 0 && now.hits[0].lines.length > 0);
  const [t1, t2] = await Promise.all([s.searchTopic("tests", 10), s.searchTopic("database", 10)]);
  assert.equal(t1.cancelled, true);
  assert.equal(t2.topic, "Database");
  assert.equal(t2.hits[0].strength, "strong");
  assert.equal(t2.counts.strong, 1);
  // Lanes are separate.
  const [n, t] = await Promise.all([s.searchText("main", 10), s.searchNames("lib", 10)]);
  assert.equal(n.cancelled, false);
  assert.equal(t.cancelled, false);
});

test("the mock backend answers search, and refuses with no repository", async () => {
  const b = createMockBackend("small", (run) => run());
  const a = await b.searchNames("lib", 5);
  assert.ok(a.hits.length > 0);
  const empty = createMockBackend("empty", (run) => run());
  await assert.rejects(empty.searchNames("lib", 5), code("noRepository"));
  const indexing = createMockSearch(() => SMALL_NODES, () => true, 0, () => false);
  await assert.rejects(indexing.searchNames("lib", 5), code("notFound"));
  // A symbol's text hit names its file and its own short name.
  const s = createMockSearch(() => SMALL_NODES, () => true, 0);
  const t = await s.searchText("bump", 5);
  assert.equal(t.hits[0].name, "bump");
  assert.equal(t.hits[0].file, SMALL_NODES[1].id);
});
