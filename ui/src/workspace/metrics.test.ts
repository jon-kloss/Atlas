import assert from "node:assert/strict";
import { test } from "node:test";
import { api } from "../api/client.ts";
import { createMockBackend } from "../api/mock/index.ts";
import { loadMetrics } from "./metrics.ts";

test("lens changes request the same ids and preserve independent heights and colours", async (t) => {
  const ids = ["fedcba9876543210", "0000000000000042"];
  t.mock.method(api, "getBlockMetrics", async (requested: string[], lens: string, theme: string) => {
    assert.deepEqual(requested, ids);
    assert.equal(lens, "dependencies");
    assert.equal(theme, "blueprint");
    return {
      meta: { total: 2, valueUnit: "normalised height" },
      rows: [
        { id: ids[1], value: 1, name: "#CFE3EE", flags: 0x10 },
        { id: ids[0], value: 0, name: "#D55E00", flags: 0x21 },
      ],
    };
  });
  const metrics = await loadMetrics("dependencies", ids, "blueprint");
  assert.deepEqual(metrics.get(ids[0]), { height: 0.2, color: "#D55E00", landmark: true, hub: false });
  assert.deepEqual(metrics.get(ids[1]), { height: 5, color: "#CFE3EE", landmark: false, hub: true });
});

test("the mock samples requested files in order, even when a save removes one", async () => {
  const backend = createMockBackend("links-many");
  const { rows } = await backend.listRankedFiles(null, "size", true);
  const ids = rows.slice(-3).map((r) => r.id);
  assert.equal(ids.length, 3);
  for (const lens of await backend.listLenses()) {
    const frame = await backend.getBlockMetrics([...ids, "ffffffffffffffff"], lens.id, "night");
    assert.deepEqual(frame.rows.map((r) => r.id), ids);
    for (const row of frame.rows) {
      assert.match(row.name, /^#[0-9a-f]{6}$/i);
      assert.ok(row.value >= 0 && row.value <= 1);
    }
  }
});
