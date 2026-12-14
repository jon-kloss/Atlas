import test from "node:test";
import assert from "node:assert/strict";
import { fitTransform } from "./geometry.ts";
import { CITY_ALPHA, CITY_ALPHA_DIMMED, MIN_MARK_PX, TINT_MAX, TINT_MIN, cityAlpha, rowToPx, tintAlpha } from "./marks.ts";

const BOUNDS = [-450, -300, 450, 300] as const;
// 216 by 104 with 4 px around: 0.16 px a cell, the origin at (108, 52).
const fit = fitTransform(BOUNDS, 216, 104);

test("a row maps to pixels from the bounds' south-west corner, north up", () => {
  const [x, y, w, h] = rowToPx(fit, BOUNDS, 450, 300, 100, 50);
  assert.ok(Math.abs(x - 108) < 1e-9);
  assert.ok(Math.abs(y - (52 - 50 * 0.16)) < 1e-9);
  assert.ok(Math.abs(w - 16) < 1e-9);
  assert.ok(Math.abs(h - 8) < 1e-9);
});

test("a one-cell building grows to the smallest mark about its centre", () => {
  const [x, y, w, h] = rowToPx(fit, BOUNDS, 450, 300, 1, 1, MIN_MARK_PX);
  assert.equal(w, MIN_MARK_PX);
  assert.equal(h, MIN_MARK_PX);
  // Centre kept: the cell's centre is half a cell east and north of the origin.
  assert.ok(Math.abs(x + w / 2 - (108 + 0.5 * 0.16)) < 1e-9);
  assert.ok(Math.abs(y + h / 2 - (52 - 0.5 * 0.16)) < 1e-9);
  // A big row keeps its size.
  assert.ok(Math.abs(rowToPx(fit, BOUNDS, 0, 0, 100, 100, MIN_MARK_PX)[2] - 16) < 1e-9);
});

test("a district tint's alpha rises with the share and is clamped", () => {
  assert.equal(tintAlpha(0), TINT_MIN);
  const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-12, `${a} near ${b}`);
  near(tintAlpha(1000), TINT_MAX);
  near(tintAlpha(5000), TINT_MAX);
  assert.equal(tintAlpha(-3), TINT_MIN);
  assert.equal(tintAlpha(Number.NaN), TINT_MIN);
  assert.ok(tintAlpha(250) < tintAlpha(500) && tintAlpha(500) < tintAlpha(750));
});

test("the city is dimmed while a set is lit", () => {
  assert.equal(cityAlpha(false), CITY_ALPHA);
  assert.equal(cityAlpha(true), CITY_ALPHA_DIMMED);
  assert.ok(CITY_ALPHA_DIMMED < CITY_ALPHA);
});
