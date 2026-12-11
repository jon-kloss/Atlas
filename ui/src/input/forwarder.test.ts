// Run with `pnpm test` (node --test).

import { test } from "node:test";
import assert from "node:assert/strict";
import { Forwarder, SendStats } from "./forwarder.ts";
import type { InputTransport } from "./transport.ts";

Object.assign(globalThis, { window: { devicePixelRatio: 1, innerHeight: 100 } });

function setup() {
  const sent: number[] = [];
  const transport = {
    id: "invoke",
    send: (_bytes: Uint8Array, seq: number) => {
      sent.push(seq);
      return Promise.resolve();
    },
    close: () => {},
  } as unknown as InputTransport;
  const fwd = new Forwarder(transport);
  fwd.stats = new SendStats();
  return { fwd, sent };
}

const move = (isTrusted: boolean) =>
  ({ isTrusted, button: 0, buttons: 0, clientX: 1, clientY: 2 }) as PointerEvent;

test("with no real phase the real events are dropped, synthetic ones are not", () => {
  const { fwd, sent } = setup();
  fwd.ignoreReal = true;
  fwd.pointer(0, "pointermove", move(true));
  fwd.pointer(1, "pointermove", move(false));
  assert.equal(sent.length, 1);
  assert.equal(fwd.stats!.total("real"), 0);
  assert.equal(fwd.stats!.total("synthetic"), 1);
});

test("real events are forwarded and counted by default", () => {
  const { fwd, sent } = setup();
  fwd.pointer(0, "pointermove", move(true));
  assert.equal(sent.length, 1);
  assert.equal(fwd.stats!.total("real"), 1);
});
