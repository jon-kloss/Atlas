// The mock's error scenario agrees with itself (#520): a first open that
// fails builds no city, so the minimap is empty; and the good scenarios'
// Shape counts as many districts as the minimap shows units.
import assert from "node:assert/strict";
import { test } from "node:test";
import { createMockBackend } from "./index.ts";

test("the error scenario has no city", async () => {
  const backend = createMockBackend("error", (run) => run());
  assert.equal((await backend.getMinimap()).meta.count, 0);
});

test("the small scenario's Shape counts the minimap's units", async () => {
  const backend = createMockBackend("small", (run) => run());
  const shape = await backend.getRepoOverview();
  const units = (await backend.getMinimap()).meta.count;
  assert.equal(units, 3);
  assert.equal(shape.kind === "repo" ? shape.units : -1, units);
});
