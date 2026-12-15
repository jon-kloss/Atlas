import { test } from "node:test";
import assert from "node:assert/strict";
import { stillOwns } from "./litOwner.ts";

test("a writer owns the set only while its label is the last written", () => {
  assert.equal(stillOwns("a", "a"), true);
  assert.equal(stillOwns("b", "a"), false);
  assert.equal(stillOwns(null, "a"), false);
  assert.equal(stillOwns("a", null), false);
  assert.equal(stillOwns(null, null), false);
});
