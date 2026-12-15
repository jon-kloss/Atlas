// What the Blast radius tool lights and lists (#449).

import { test } from "node:test";
import assert from "node:assert/strict";
import type { NodeRef } from "../api/bindings.ts";
import type { LinkRow } from "../api/frame.ts";
import { blastLight, blastTable, rowsByDepth } from "./blast.ts";

const row = (id: string, depth: number): LinkRow => ({
  id,
  kind: "file",
  direction: null,
  edgeKind: null,
  confidence: null,
  depth,
  level: null,
  count: 0,
  group: 0,
  line: 0,
  name: `${id}.rs`,
  path: `src/${id}.rs`,
});

const node = (kind: NodeRef["kind"]): NodeRef => ({ id: "00000000000000aa", kind, name: "a", path: "src/a" });

test("dependants light at their layer less one; a selected file at the brightest tier", () => {
  const rows = [row("0000000000000001", 1), row("0000000000000002", 2), row("0000000000000003", 5)];
  assert.deepEqual(blastLight(node("file"), rows), {
    nodes: ["00000000000000aa", "0000000000000001", "0000000000000002", "0000000000000003"],
    tiers: [0, 0, 1, 4],
  });
  // A symbol or a folder lights only its dependants.
  for (const kind of ["symbol", "module", "unit"] as const) {
    assert.deepEqual(blastLight(node(kind), rows).tiers, [0, 1, 4]);
  }
  // Nothing depends on it: nothing is lit, not even a selected file.
  for (const kind of ["file", "symbol"] as const) {
    assert.deepEqual(blastLight(node(kind), []), { nodes: [], tiers: [] });
  }
});

test("rows group by layer in answer order and are cut at the limit", () => {
  const rows = [row("01", 1), row("02", 1), row("03", 2), row("04", 3), row("05", 3)];
  assert.deepEqual(
    rowsByDepth(rows).map((g) => [g.depth, g.rows.map((r) => r.id)]),
    [
      [1, ["01", "02"]],
      [2, ["03"]],
      [3, ["04", "05"]],
    ],
  );
  assert.deepEqual(
    rowsByDepth(rows, 3).map((g) => [g.depth, g.rows.length]),
    [
      [1, 2],
      [2, 1],
    ],
  );
  assert.deepEqual(rowsByDepth([]), []);
});

test("blastTable lists files nearest layer first, then by path", () => {
  const rows = [row("c", 2), row("b", 1), row("a", 2)].map((r) => ({ ...r, path: `src/${r.id}.rs` }));
  const t = blastTable(rows);
  assert.equal(t.name, "blast-radius");
  assert.deepEqual(t.columns, ["depth", "name", "path"]);
  assert.deepEqual(t.rows, [
    [1, "b.rs", "src/b.rs"],
    [2, "a.rs", "src/a.rs"],
    [2, "c.rs", "src/c.rs"],
  ]);
});
