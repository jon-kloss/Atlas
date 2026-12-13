import { test } from "node:test";
import assert from "node:assert/strict";
import { DOCKED_SPAN, INSPECTOR_WIDTH, RAIL_WIDTH, expandForClose, expandWidth, leftWidth } from "./dockedSizes.ts";
import { maxWidth } from "../inspectorSize.ts";

test("the left column widens by the tool panel while a tool is open", () => {
  assert.equal(leftWidth(false), RAIL_WIDTH);
  assert.equal(leftWidth(true), 72 + 280);
});

test("expand brings back the last open width, else 420", () => {
  assert.equal(expandWidth(null), INSPECTOR_WIDTH);
  assert.equal(expandWidth(0), INSPECTOR_WIDTH);
  assert.equal(expandWidth(Number.NaN), INSPECTOR_WIDTH);
  assert.equal(expandWidth(512), 512);
});

test("only a new close request opens a collapsed inspector", () => {
  assert.equal(expandForClose(0, 1, 0), true);
  assert.equal(expandForClose(1, 1, 0), false);
  assert.equal(expandForClose(0, 1, 420), false);
});

test("the docked inspector's maximum is Rust's", () => {
  assert.equal(maxWidth(DOCKED_SPAN), 1600);
});
