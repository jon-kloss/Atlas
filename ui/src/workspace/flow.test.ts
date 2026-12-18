import { test } from "node:test";
import assert from "node:assert/strict";
import { pathDescription } from "./flow.ts";

test("a reverse dependency is never presented in the requested direction", () => {
  assert.equal(pathDescription("toFrom", 2), "Only the reverse path exists · To → From · 2 stops");
  assert.equal(pathDescription("fromTo", 3363), "Shortest path · From → To · 3363 stops");
  assert.equal(pathDescription("none", 0), "No indexed path in either direction.");
});
