import assert from "node:assert/strict";
import { test } from "node:test";
import type { LinkRow } from "../api/frame.ts";
import { chains, pathLight } from "./path.ts";

const row = (id: string, group: number, count: number): LinkRow => ({
  id,
  kind: "file",
  direction: null,
  edgeKind: null,
  confidence: null,
  depth: 0,
  level: null,
  count,
  group,
  line: 0,
  name: id,
  path: id,
});

test("rows are grouped by path and ordered by step", () => {
  const c = chains([row("b", 1, 1), row("a", 1, 0), row("x", 0, 1), row("w", 0, 0)]);
  assert.deepEqual(c.map((p) => p.steps.map((s) => s.id)), [["w", "x"], ["a", "b"]]);
  assert.deepEqual(chains([]), []);
});

test("a path lights all its files at the brightest tier", () => {
  const [p] = chains([row("a", 0, 0), row("b", 0, 1), row("c", 0, 2)]);
  assert.deepEqual(pathLight(p!), { nodes: ["a", "b", "c"], tiers: [0, 0, 0] });
});
