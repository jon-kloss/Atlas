// Run with `pnpm test` (node --test). Checks the encoder against the bytes
// the Rust decoder test also reads.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { encode, eventKind, Key, keyOf, LEN, type InputRecord } from "./message.ts";

const fixture = JSON.parse(
  readFileSync(new URL("./fixture.json", import.meta.url), "utf8"),
) as { message: InputRecord; bytes: number[] };

test("encoder matches the shared fixture", () => {
  const bytes = encode(fixture.message);
  assert.equal(bytes.length, LEN);
  assert.deepEqual(Array.from(bytes), fixture.bytes);
});

test("encoder writes into an offset view", () => {
  const big = new Uint8Array(LEN + 8);
  encode(fixture.message, big.subarray(8));
  assert.deepEqual(Array.from(big.subarray(8)), fixture.bytes);
});

test("keys follow SDD 17.2", () => {
  assert.equal(keyOf({ key: "ArrowLeft", code: "ArrowLeft" }), Key.left);
  assert.equal(keyOf({ key: "+", code: "Equal" }), Key.zoomIn);
  assert.equal(keyOf({ key: "-", code: "Minus" }), Key.zoomOut);
  assert.equal(keyOf({ key: "z", code: "KeyW" }), Key.up); // AZERTY Z is at W
  assert.equal(keyOf({ key: "q", code: "KeyQ" }), Key.rotateLeft);
  assert.equal(keyOf({ key: "r", code: "KeyR" }), Key.tiltUp);
  assert.equal(keyOf({ key: "Home", code: "Home" }), Key.home);
  assert.equal(keyOf({ key: "x", code: "KeyX" }), Key.other);
});

test("report kinds", () => {
  assert.equal(eventKind("pointercancel"), "pointer");
  assert.equal(eventKind("wheel"), "wheel");
  assert.equal(eventKind("keyup"), "key");
});
