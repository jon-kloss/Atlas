// The mock search (#424) answers as Rust does: names at once, text and
// topics after the pause, a newer request making the older one cancelled.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockSearch, MAX_REASONS, MAX_TEXT_LINES, NO_TEXT_INDEX, subsequence } from "./search.ts";
import { createMockBackend } from "./index.ts";
import { SEARCH_NODES, SMALL_NODES } from "./fixture.ts";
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
  const [t1, t2] = await Promise.all([s.searchTopic("tests", 10), s.searchTopic("config", 10)]);
  assert.equal(t1.cancelled, true);
  assert.equal(t2.topic, "Configuration");
  assert.equal(t2.cancelled, false);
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
  assert.equal(t.hits[0].name, "Counter::bump");
  assert.equal(t.hits[0].file, SMALL_NODES[1].id);
});

// Shaped like the real answers (#521).
const real = () => createMockSearch(() => SEARCH_NODES, () => true, 0, () => true, { generatedSymbols: true });

test("text hits: several kinds and lines, a line on a file or a symbol but never both", async () => {
  const a = await real().searchText("config", 50);
  assert.equal(a.hits.length, 50);
  assert.equal(a.truncated, true);
  assert.ok(a.total > 50);
  assert.ok(a.hits.some((h) => h.columns.length > 1), "a hit with several kinds of text");
  assert.ok(a.hits.some((h) => h.lines.length === MAX_TEXT_LINES), "a three-line hit");
  assert.ok(a.hits.every((h) => h.lines.length <= MAX_TEXT_LINES));
  const seen = new Map<string, string>();
  for (const h of (await real().searchText("the", 50)).hits) {
    for (const l of h.lines) {
      const key = `${h.file}:${l.line}`;
      assert.equal(seen.get(key) ?? h.id, h.id, `line ${key} on one hit only`);
      seen.set(key, h.id);
    }
  }
});

test("topics: a known topic has its title and big groups; reasons with and without lines", async () => {
  const a = await real().searchTopic("tests", 100);
  assert.equal(a.topic, "Tests");
  assert.ok(a.counts.strong > 1000, `strong ${a.counts.strong}`);
  assert.equal(a.total, a.counts.strong + a.counts.likely + a.counts.mentioned);
  assert.equal(a.hits.length, 100);
  assert.equal(a.truncated, true);
  assert.equal(a.hits[0].strength, "strong");
  const reasons = a.hits.flatMap((h) => h.reasons);
  assert.ok(reasons.some((r) => r.line == null), "a reason with no line");
  const config = (await real().searchTopic("config", 100)).hits.flatMap((h) => h.reasons);
  assert.ok(config.some((r) => r.line != null && r.count > 1), "a reason seen in several places");
  assert.ok(a.hits.some((h) => h.moreReasons > 0), "a long reason list");
  assert.ok(a.hits.every((h) => h.reasons.length <= MAX_REASONS));
  // Aliases find the topic too.
  assert.equal((await real().searchTopic("settings", 10)).topic, "Configuration");
});

test("topics: a plain word is no topic and has no Strong; a word nothing uses finds nothing", async () => {
  const plain = await real().searchTopic("buffer", 100);
  // "walker" names no file: Mentioned only, as on a real repository.
  const walker = await real().searchTopic("walker", 100);
  assert.ok(walker.counts.mentioned > 0);
  assert.equal(walker.counts.strong + walker.counts.likely, 0);
  assert.equal(plain.topic, null);
  assert.ok(plain.hits.length > 0);
  assert.equal(plain.counts.strong, 0);
  assert.ok(plain.counts.likely > 0 && plain.counts.mentioned > 0);
  const none = await real().searchTopic("zzqx", 100);
  assert.equal(none.topic, null);
  assert.deepEqual(none.hits, []);
  assert.equal(none.total, 0);
});

test("no text index: text says so and finds nothing; topics say so and use no text", async () => {
  const s = createMockSearch(() => SEARCH_NODES, () => true, 0, () => true, { generatedSymbols: true, textIndex: false });
  const t = await s.searchText("config", 50);
  assert.deepEqual(t.hits, []);
  assert.deepEqual(t.notes, [NO_TEXT_INDEX]);
  const p = await s.searchTopic("config", 100);
  assert.deepEqual(p.notes, [NO_TEXT_INDEX]);
  assert.ok(p.hits.length > 0);
  assert.ok(p.hits.every((h) => h.reasons.every((r) => !/says|uses/.test(r.text))));
});

test("the search scenario's topic answer is slow enough to see the waiting line", async () => {
  const s = createMockSearch(() => SEARCH_NODES, () => true, 0, () => true, { topicPauseMs: 120 });
  const start = Date.now();
  await s.searchTopic("tests", 10);
  assert.ok(Date.now() - start >= 100);
});
