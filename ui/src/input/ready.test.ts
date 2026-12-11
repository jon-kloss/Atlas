// Run with `pnpm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { runAttempts, waitUntil } from "./ready.ts";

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

test("a disturbed attempt is retried and counted", async () => {
  const seen: number[] = [];
  const r = await runAttempts(3, async (n) => {
    seen.push(n);
    return n < 2 ? "retry" : "measured";
  });
  assert.deepEqual(r, { kind: "done", value: "measured", restarts: 1 });
  assert.deepEqual(seen, [1, 2]);
});

test("at most max attempts, then exhausted", async () => {
  let calls = 0;
  const r = await runAttempts(3, async () => {
    calls++;
    return "retry";
  });
  assert.deepEqual(r, { kind: "exhausted", restarts: 2 });
  assert.equal(calls, 3);
});

test("not visible or cancelled ends the series at once", async () => {
  assert.deepEqual(await runAttempts(3, async () => "not-visible"), {
    kind: "not-visible",
    restarts: 0,
  });
  let calls = 0;
  const r = await runAttempts(3, async (n) => {
    calls++;
    return n === 1 ? "retry" : "cancelled";
  });
  assert.deepEqual(r, { kind: "cancelled", restarts: 1 });
  assert.equal(calls, 2);
});

test("a stuck attempt ends the series at once", async () => {
  let calls = 0;
  const r = await runAttempts(3, async () => {
    calls++;
    return "stuck";
  });
  assert.deepEqual(r, { kind: "stuck", restarts: 0 });
  assert.equal(calls, 1);
});
