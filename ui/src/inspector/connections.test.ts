import assert from "node:assert/strict";
import { test } from "node:test";
import type { LinkRow } from "../api/frame.ts";
import { buildItems } from "./connections.ts";

const row = (n: number, over: Partial<LinkRow> = {}): LinkRow => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "file",
  direction: "out",
  edgeKind: "imports",
  confidence: "resolved",
  depth: 0,
  level: null,
  count: 1,
  group: 0,
  line: 0,
  name: `f${n}.rs`,
  path: `src/f${n}.rs`,
  ...over,
});

test("groups by direction then kind, out first, kinds in order", () => {
  const rows = [
    row(1, { direction: "in", edgeKind: "calls" }),
    row(2, { edgeKind: "calls" }),
    row(3, { edgeKind: "imports" }),
    row(4, { direction: "in", edgeKind: "imports" }),
  ];
  const { items, shown } = buildItems(rows, false);
  assert.equal(shown, 4);
  assert.deepEqual(
    items.map((i) => (i.type === "row" ? i.row.name : `${i.type}:${i.key}`)),
    [
      "direction:out", "group:out/imports", "f3.rs", "group:out/calls", "f2.rs",
      "direction:in", "group:in/imports", "f4.rs", "group:in/calls", "f1.rs",
    ],
  );
});

test("a group orders by references, then path, and counts files and references", () => {
  const rows = [row(3, { count: 1 }), row(1, { count: 1 }), row(2, { count: 5 })];
  const { items } = buildItems(rows, false);
  const g = items[1];
  assert.equal(g.type, "group");
  if (g.type === "group") assert.deepEqual([g.files, g.references], [3, 7]);
  assert.deepEqual(items.slice(2).map((i) => (i.type === "row" ? i.row.name : "")), ["f2.rs", "f1.rs", "f3.rs"]);
});

test("possible rows are left out until asked, and counted", () => {
  const rows = [row(1), row(2, { confidence: "possible" }), row(3, { confidence: "possible", direction: "in" })];
  const off = buildItems(rows, false);
  assert.equal(off.shown, 1);
  assert.equal(off.hiddenPossible, 2);
  assert.ok(!off.items.some((i) => i.type === "direction" && i.direction === "in"));
  const on = buildItems(rows, true);
  assert.equal(on.shown, 3);
  assert.equal(on.hiddenPossible, 0);
});

test("the same input gives the same items and the input is not reordered", () => {
  const rows = [row(2), row(1)];
  const copy = [...rows];
  assert.deepEqual(buildItems(rows, true), buildItems(rows, true));
  assert.deepEqual(rows, copy);
});

test("nothing in, nothing out", () => {
  assert.deepEqual(buildItems([], true), { items: [], shown: 0, hiddenPossible: 0 });
});

test("a file in two groups counts once in its direction (#506)", () => {
  const rows = [
    row(1, { direction: "in", edgeKind: "calls" }),
    row(1, { direction: "in", edgeKind: "imports" }),
    row(2, { direction: "in", edgeKind: "imports" }),
  ];
  const d = buildItems(rows, false).items.find((i) => i.type === "direction");
  assert.ok(d && d.type === "direction");
  assert.equal(d.files, 2);
});

test("changes together stands apart from the directions, one row per file (#506)", () => {
  const rows = [
    row(1, { direction: "in", edgeKind: "changesWith", count: 2 }),
    row(1, { direction: "out", edgeKind: "changesWith", count: 4 }),
    row(2, { direction: "out", edgeKind: "imports" }),
  ];
  const { items, shown } = buildItems(rows, false);
  assert.equal(shown, 2);
  assert.deepEqual(items.map((i) => i.type), ["direction", "group", "row", "together", "row"]);
  const t = items[3];
  assert.ok(t.type === "together");
  assert.equal(t.files, 1);
  assert.equal(t.times, 4);
  // The heading is shown once: there is no second group header under it (#533).
  assert.ok(!items.some((i) => i.type === "group" && i.kind === "changesWith"));
  assert.ok(!items.some((i) => i.type === "direction" && i.direction === "in"));
});

test("a possible changes-together file is hidden and counted once; the surest end wins (#506)", () => {
  const both = (c1: "likely" | "resolved", c2: "likely" | "resolved") => [
    row(1, { direction: "in", edgeKind: "changesWith", confidence: c1, count: 3 }),
    row(1, { direction: "out", edgeKind: "changesWith", confidence: c2, count: 3 }),
  ];
  const p = both("likely", "likely").map((r) => ({ ...r, confidence: "possible" as const }));
  assert.equal(buildItems(p, false).hiddenPossible, 1);
  for (const rows of [both("likely", "resolved"), both("resolved", "likely")]) {
    const r = buildItems(rows, false).items.find((i) => i.type === "row");
    assert.ok(r && r.type === "row" && r.row.confidence === "resolved");
  }
});
