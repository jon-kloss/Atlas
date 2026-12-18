import { test } from "node:test";
import assert from "node:assert/strict";
import { layoutCity, matches } from "./geometry.ts";

test("file plots have unique coordinates and stable order for 65,536 files", () => {
  const rows = Array.from({ length: 65536 }, (_, i) => ({
    id: String(i),
    path: "src/group" + (i % 2048) + "/f" + i + ".rs",
    value: i % 500,
  }));
  const city = layoutCity(rows);
  assert.equal(city.blocks.length, 65536);
  assert.equal(city.plots.length, 2048);
  assert.equal(new Set(city.blocks.map((b) => b.x + "/" + b.z)).size, 65536);
  const reversed = layoutCity(rows.reverse());
  assert.deepEqual(reversed.blocks, city.blocks);
  assert.equal(matches(city.blocks, "GROUP0/ f0.rs")[0].id, "0");
});
test("root files and repository text are preserved verbatim", () => {
  const b = layoutCity([{ id: "1", path: "<file>.rs", value: 0 }]).blocks[0];
  assert.equal(b.folder, ".");
  assert.equal(b.name, "<file>.rs");
  assert.ok(b.height > 0);
});
