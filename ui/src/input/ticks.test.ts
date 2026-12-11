// Run with `pnpm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { tickLag } from "./ticks.ts";

test("tick lag is time past the next event's slot, never negative", () => {
  // 1000 Hz: event 4 is due at 4 ms.
  assert.equal(tickLag(4, 4, 1000), 0);
  assert.equal(tickLag(10, 4, 1000), 6);
  assert.equal(tickLag(2, 4, 1000), 0);
  assert.equal(tickLag(0, 0, 1000), 0);
});
