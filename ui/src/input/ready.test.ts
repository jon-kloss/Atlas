// Run with `pnpm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { waitUntil } from "./ready.ts";

/** A fake clock that sleeping advances. */
function clock() {
  let t = 0;
  return { now: () => t, sleep: async (ms: number) => void (t += ms) };
}

test("resolves true as soon as the condition holds", async () => {
  const c = clock();
  let calls = 0;
  const ok = await waitUntil(() => ++calls >= 3, 1000, 100, c.now, c.sleep);
  assert.equal(ok, true);
  assert.equal(calls, 3);
  assert.equal(c.now(), 200);
});

test("resolves false at the deadline", async () => {
  const c = clock();
  const ok = await waitUntil(async () => false, 1000, 100, c.now, c.sleep);
  assert.equal(ok, false);
  assert.equal(c.now(), 1000);
});
