// Run with `pnpm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { pace, tickLag } from "./ticks.ts";

test("tick lag is time past the next event's slot, never negative", () => {
  // 1000 Hz: event 4 is due at 4 ms.
  assert.equal(tickLag(4, 4, 1000), 0);
  assert.equal(tickLag(10, 4, 1000), 6);
  assert.equal(tickLag(2, 4, 1000), 0);
  assert.equal(tickLag(0, 0, 1000), 0);
});

test("catching up dispatches every overdue slot at once", () => {
  // 1000 Hz, 7.5 ms in: slots 0..7 are due.
  assert.deepEqual(pace(7.5, 0, 0, 100, 1000, true), { dispatch: 8, dropped: 0, slot: 8 });
  assert.deepEqual(pace(7.5, 8, 8, 100, 1000, true), { dispatch: 0, dropped: 0, slot: 8 });
  // Never past the total.
  assert.deepEqual(pace(500, 0, 0, 10, 1000, true), { dispatch: 10, dropped: 0, slot: 10 });
});

test("without catching up one event per tick and the rest are dropped", () => {
  assert.deepEqual(pace(7.5, 0, 0, 100, 1000, false), { dispatch: 1, dropped: 7, slot: 8 });
  assert.deepEqual(pace(7.9, 8, 1, 100, 1000, false), { dispatch: 0, dropped: 0, slot: 8 });
  assert.deepEqual(pace(8.0, 8, 1, 100, 1000, false), { dispatch: 1, dropped: 0, slot: 9 });
  // A display-rate generator ticking faster than its slots never drops.
  assert.deepEqual(pace(9, 1, 1, 100, 120, false), { dispatch: 1, dropped: 0, slot: 2 });
  assert.deepEqual(pace(500, 3, 10, 10, 1000, false), { dispatch: 0, dropped: 0, slot: 3 });
});
