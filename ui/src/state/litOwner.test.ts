import { test } from "node:test";
import assert from "node:assert/strict";
import { stillOwns } from "./litOwner.ts";

test("a writer owns only a set with its label, or nothing lit", () => {
  assert.equal(stillOwns({ label: "a" }, "a"), true);
  assert.equal(stillOwns(null, "a"), true);
  assert.equal(stillOwns({ label: "b" }, "a"), false);
  assert.equal(stillOwns({ label: "a" }, null), false);
  assert.equal(stillOwns(null, null), false);
});
