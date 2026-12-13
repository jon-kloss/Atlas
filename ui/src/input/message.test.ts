// Run with `pnpm test` (node --test). Checks the encoder against the bytes
// the Rust decoder test also reads.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  BUTTON_BACK,
  BUTTON_FORWARD,
  BUTTON_MIDDLE,
  BUTTON_NONE,
  BUTTON_PRIMARY,
  BUTTON_SECONDARY,
  encode,
  eventKind,
  Key,
  keyOf,
  LEN,
  type InputRecord,
} from "./message.ts";

const fixture = JSON.parse(
  readFileSync(new URL("./fixture.json", import.meta.url), "utf8"),
) as {
  message: InputRecord;
  bytes: number[];
  buttons: Record<string, number>;
  keys: Record<string, number>;
};

test("encoder matches the shared fixture", () => {
  const bytes = encode(fixture.message);
  assert.equal(bytes.length, LEN);
  assert.deepEqual(Array.from(bytes), fixture.bytes);
});

test("button numbers match the shared fixture", () => {
  assert.deepEqual(fixture.buttons, {
    primary: BUTTON_PRIMARY,
    middle: BUTTON_MIDDLE,
    secondary: BUTTON_SECONDARY,
    back: BUTTON_BACK,
    forward: BUTTON_FORWARD,
    none: BUTTON_NONE,
  });
});

test("key codes match the shared fixture", () => {
  assert.deepEqual(fixture.keys, { ...Key });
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
  assert.equal(keyOf({ key: "z", code: "KeyW" }), Key.panUp); // AZERTY Z is at W
  assert.equal(keyOf({ key: "q", code: "KeyQ" }), Key.rotateLeft);
  assert.equal(keyOf({ key: "r", code: "KeyR" }), Key.tiltUp);
  assert.equal(keyOf({ key: "Home", code: "Home" }), Key.home);
  assert.equal(keyOf({ key: "x", code: "KeyX" }), Key.other);
});

test("report kinds", () => {
  assert.equal(eventKind("pointercancel"), "pointer");
  assert.equal(eventKind("pointerleave"), "pointer");
  assert.equal(eventKind("wheel"), "wheel");
  assert.equal(eventKind("keyup"), "key");
});
