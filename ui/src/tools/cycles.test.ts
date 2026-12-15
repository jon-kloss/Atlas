// What the Cycles and Unused tools list and light (#509).

import { test } from "node:test";
import assert from "node:assert/strict";
import type { LinkRow, LinksFrame } from "../api/frame.ts";
import { cycleLight, cycleStart, cyclesOf, unusedOf } from "./cycles.ts";

const row = (id: string, over: Partial<LinkRow> = {}): LinkRow => ({
  id,
  kind: "file",
  direction: null,
  edgeKind: null,
  confidence: null,
  depth: 0,
  level: null,
  count: 0,
  group: 0,
  line: 0,
  name: `${id}.rs`,
  path: `src/${id}.rs`,
  ...over,
});

const cyclesFrame = (rows: LinkRow[], sizes: number[]): LinksFrame => ({
  meta: { total: rows.length, grain: "file", includePossible: false, summary: { query: "cycles", modules: false, sizes } },
  rows,
});

test("cycles come out largest first, members in loop order, off-loop members last", () => {
  const frame = cyclesFrame(
    [
      row("a", { group: 0, count: 2 }),
      row("b", { group: 0, count: 1 }),
      row("c", { group: 0, count: 0 }),
      row("x", { group: 1, count: 1 }),
      row("y", { group: 1, count: 2 }),
    ],
    [3, 2],
  );
  const cycles = cyclesOf(frame);
  assert.deepEqual(cycles.map((c) => [c.group, c.size]), [[0, 3], [1, 2]]);
  assert.deepEqual(cycles[0].members.map((m) => m.id), ["b", "a", "c"]);
  assert.equal(cycleStart(cycles[0]), "b");
  assert.deepEqual(cycleLight(cycles[1]), { nodes: ["x", "y"], tiers: [0, 0] });
  // The key follows the members, not the order or the number.
  assert.equal(cyclesOf(cyclesFrame([row("b", { group: 5 }), row("a", { group: 5 }), row("c", { group: 5 })], [0, 0, 0, 0, 0, 3]))[0].key, cycles[0].key);
});

test("no cycles, and another query's frame, give nothing", () => {
  assert.deepEqual(cyclesOf(cyclesFrame([], [])), []);
  const other: LinksFrame = { meta: { total: 0, grain: "file", includePossible: false, summary: { query: "hubs", nonTestFiles: 0 } }, rows: [] };
  assert.deepEqual(cyclesOf(other), []);
  assert.equal(unusedOf(other), null);
});

test("unused rows split into files, symbols and the possibly unused group", () => {
  const frame: LinksFrame = {
    meta: {
      total: 4,
      grain: "symbol",
      includePossible: true,
      summary: { query: "unused", files: 1, possiblyUnusedFiles: 1, symbols: 1, possiblyUnusedSymbols: 1, note: "provisional" },
    },
    rows: [
      row("f", { level: "unused" }),
      row("g", { level: "possiblyUnused" }),
      row("s", { kind: "symbol", level: "unused", line: 4 }),
      row("t", { kind: "symbol", level: "possiblyUnused", line: 9 }),
    ],
  };
  const u = unusedOf(frame)!;
  assert.deepEqual([u.files.length, u.symbols.length, u.possibly.length], [1, 1, 2]);
  assert.deepEqual(u.counts, { files: 1, symbols: 1, possibly: 2 });
  assert.equal(u.note, "provisional");
});
