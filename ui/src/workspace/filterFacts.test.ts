import assert from "node:assert/strict";
import { test } from "node:test";
import { api } from "../api/client.ts";
import { createMockBackend } from "../api/mock/index.ts";
import { loadFilterFacts } from "./filterFacts.ts";

test("a filter requests raw facts for placed ids, preserving zero and independent classes", async (t) => {
  const ids = ["0000000000000021", "0000000000000022", "0000000000000023"];
  const fetch = t.mock.method(api, "getBlockMetrics", async (...args: unknown[]) => {
    assert.deepEqual(args, [ids, "language", "blueprint", true]);
    return {
      meta: { total: 2, valueUnit: "lines" },
      rows: [
        { id: ids[1], value: 0, name: "Other", flags: 0 },
        { id: ids[0], value: 0, name: "Rust", flags: 1 },
      ],
    };
  });
  assert.equal((await loadFilterFacts([], "language", "blueprint")).size, 0);
  const facts = await loadFilterFacts(ids, "language", "blueprint");
  assert.equal(fetch.mock.callCount(), 1);
  assert.deepEqual(facts.get(ids[0]), { value: 0, category: "Rust" });
  assert.deepEqual(facts.get(ids[1]), { value: null, category: "Other" });
  assert.equal(facts.has(ids[2]), false);
});

test("an older backend returning normalized heights cannot silently supply filter values", async (t) => {
  t.mock.method(api, "getBlockMetrics", async () => ({
    meta: { total: 0, valueUnit: "normalised height" }, rows: [],
  }));
  await assert.rejects(loadFilterFacts(["0000000000000021"], "size", "night"), /unavailable/);
});

test("mock facts agree with the actual map sample and cycle query, regardless of theme", async () => {
  const backend = createMockBackend("links-many");
  const { rows } = await backend.listRankedFiles(null, "size", true);
  const ids = rows.map((r) => r.id);
  const size = await backend.getBlockMetrics(ids, "size", "night", true);
  assert.equal(size.meta.valueUnit, "lines");
  assert.deepEqual(size.rows.map((r) => r.value), rows.map((r) => r.value));
  assert.ok(size.rows.every((r) => r.flags === 1 && r.value > 1));
  const cycles = await backend.getBlockMetrics(ids, "cycles", "night", true);
  assert.deepEqual(cycles, await backend.getBlockMetrics(ids, "cycles", "blueprint", true));
  assert.equal(cycles.rows.filter((r) => r.name === "In a cycle").length, 25);
  assert.equal(cycles.rows.filter((r) => r.name === "Not in a cycle" && r.value === 0).length, 2);
  for (const lens of ["custom", "churn"] as const) {
    const missing = await backend.getBlockMetrics(ids, lens, "night", true);
    assert.ok(missing.rows.every((r) => r.flags === 0 && r.name === ""));
  }
});
