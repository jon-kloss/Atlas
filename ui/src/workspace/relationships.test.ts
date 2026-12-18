import assert from "node:assert/strict";
import { test } from "node:test";
import type { LinkRow } from "../api/frame.ts";
import { layoutCity } from "./geometry.ts";
import { connectedFiles, fileLookup } from "./relationships.ts";

test("symbol links resolve to visible files, respecting direction, confidence and self links", () => {
  const city = layoutCity(["a", "b", "c"].map((id) => ({ id, path: id + ".ts", value: 1 })));
  const find = fileLookup(city);
  const row: LinkRow = {
    id: "callee", name: "run", path: "b.ts", kind: "symbol", direction: "out",
    edgeKind: "calls", confidence: "exact", depth: 1, count: 1, group: 0, line: 2, level: null,
  };
  const rows: LinkRow[] = [
    row,
    { ...row, id: "b", kind: "file" },
    { ...row, id: "self", path: "a.ts" },
    { ...row, path: "missing/b.ts", direction: "in" },
    { ...row, path: "b.ts", direction: "in", edgeKind: "changesWith" },
    { ...row, path: "c.ts", direction: "in", confidence: "possible" },
  ];
  assert.deepEqual(connectedFiles(rows, find, "a", false), { incoming: new Set(), outgoing: new Set(["b"]) });
  assert.deepEqual(connectedFiles(rows, find, "a", true), { incoming: new Set(["c"]), outgoing: new Set(["b"]) });
});
