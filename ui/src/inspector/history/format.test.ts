import { test } from "node:test";
import assert from "node:assert/strict";
import { barWidth, formatDate, formatShare } from "./format.ts";

test("dates are UTC and fixed", () => {
  assert.equal(formatDate(1_700_000_000), "14 Nov 2023");
  assert.equal(formatDate(0), "1 Jan 1970");
});

test("shares round, and a tiny one is not shown as zero", () => {
  assert.equal(formatShare(0.624), "62%");
  assert.equal(formatShare(1), "100%");
  assert.equal(formatShare(0.004), "<1%");
  assert.equal(formatShare(0), "0%");
  assert.equal(formatShare(null), "0%");
  assert.equal(formatShare(Number.NaN), "0%");
});

test("bars stay between 1 and 100 percent when there is a share", () => {
  assert.equal(barWidth(0.001), 1);
  assert.equal(barWidth(1.5), 100);
  assert.equal(barWidth(null), 0);
});
