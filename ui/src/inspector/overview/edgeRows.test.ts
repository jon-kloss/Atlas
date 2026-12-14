import assert from "node:assert/strict";
import { test } from "node:test";
import type { LinkRow } from "../../api/frame.ts";
import { sectionRows } from "./edgeRows.ts";

const row = (id: string, o: Partial<LinkRow>): LinkRow =>
  ({
    id, kind: "file", direction: "out", edgeKind: "imports", confidence: "resolved",
    depth: 0, level: null, count: 1, group: 0, line: 0, name: id, path: id, ...o,
  }) as LinkRow;

test("sections pick direction and kind, surest first", () => {
  const rows = [
    row("b", { confidence: "possible" }),
    row("a", { confidence: "exact" }),
    row("c", { direction: "in" }),
    row("d", { direction: "in", edgeKind: "calls" }),
    row("e", { edgeKind: "changesWith" }),
  ];
  assert.deepEqual(sectionRows(rows, "imports").map((r) => r.id), ["a", "b"]);
  assert.deepEqual(sectionRows(rows, "usedBy").map((r) => r.id), ["c", "d"]);
  assert.deepEqual(sectionRows(rows, "callers").map((r) => r.id), ["d"]);
  assert.deepEqual(sectionRows(rows, "callees").map((r) => r.id), []);
  assert.deepEqual(sectionRows(rows, "out").map((r) => r.id), ["a", "b"]);
});
