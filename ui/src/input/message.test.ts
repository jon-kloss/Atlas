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
  Kind,
  LEN,
  WheelClass,
  type InputRecord,
} from "./message.ts";

const fixture = JSON.parse(
  readFileSync(new URL("./fixture.json", import.meta.url), "utf8"),
) as {
  message: InputRecord;
  bytes: number[];
  buttons: Record<string, number>;
  keys: Record<string, number>;
  kinds: Record<string, number>;
  wheel: Record<string, number>;
};

/** Decodes the bytes back, as the Rust side does, for round trips. */
function decode(b: Uint8Array): InputRecord {
  const v = new DataView(b.buffer, b.byteOffset, LEN);
  const kind = Object.entries(Kind).find(([, n]) => n === v.getUint8(1))?.[0];
  assert.ok(kind, "known kind");
  return {
    kind: kind as InputRecord["kind"],
    button: v.getUint8(2),
    buttons: v.getUint8(3),
    flags: v.getUint8(4),
    transport: v.getUint8(5),
    key: v.getUint16(6, true),
    seq: v.getUint32(8, true),
    x: v.getFloat32(12, true),
    y: v.getFloat32(16, true),
    dx: v.getFloat32(20, true),
    dy: v.getFloat32(24, true),
    value: v.getFloat32(28, true),
    tJs: v.getFloat64(32, true),
  };
}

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

test("record kinds and wheel classes match the shared fixture", () => {
  assert.deepEqual(fixture.kinds, { ...Kind });
  assert.deepEqual(fixture.wheel, { ...WheelClass });
});

test("every gesture record round-trips (#133)", () => {
  const gestures: InputRecord[] = [
    { ...fixture.message, kind: "gesturePan", button: BUTTON_NONE, dx: -12.5, dy: 4, value: 0 },
    { ...fixture.message, kind: "gesturePinch", button: BUTTON_NONE, dx: 0, dy: 0, value: 1.25 },
    { ...fixture.message, kind: "gestureTwist", button: BUTTON_NONE, dx: 0, dy: 0, value: -0.5 },
    { ...fixture.message, kind: "gestureTilt", button: BUTTON_NONE, dx: 0, dy: 30, value: 0 },
    { ...fixture.message, kind: "tap", button: 3, dx: 0, dy: 0, value: 1 },
  ];
  for (const g of gestures) assert.deepEqual(decode(encode(g)), g, g.kind);
  assert.deepEqual(decode(Uint8Array.from(fixture.bytes)), fixture.message);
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
