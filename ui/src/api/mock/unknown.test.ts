// An unknown mock scenario name says so in the console (#462).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend } from "./index.ts";

test("an unknown scenario warns and falls back to small", (t) => {
  const warn = t.mock.method(console, "warn", () => {});
  createMockBackend("no-such-scenario");
  assert.equal(warn.mock.callCount(), 1);
  assert.match(String(warn.mock.calls[0]?.arguments[0]), /no-such-scenario.*small/);
  createMockBackend("constructor");
  assert.equal(warn.mock.callCount(), 2);
  createMockBackend("small");
  assert.equal(warn.mock.callCount(), 2);
});
