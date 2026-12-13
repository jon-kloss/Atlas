// Touch pointers and WebKit gesture events at the input surface (#133):
// fingers go through the recogniser and are sent as gesture records, never
// as raw pointer records; the mouse and the wheel are forwarded as before.
import { afterEach, expect, test } from "vitest";
import { syntheticEvent } from "./bench";
import { classifyWheel, type Gesture } from "./gesture";
import { attach } from "./InputSurface";

interface Sent {
  what: string;
  g?: Gesture;
}

function setup() {
  document.body.innerHTML = "";
  const surface = document.createElement("div");
  document.body.append(surface);
  const sent: Sent[] = [];
  const fwd = {
    pointer: (_t: number, kind: string) => sent.push({ what: kind }),
    wheel: () => sent.push({ what: "wheel" }),
    key: () => {},
    gesture: (_t: number, g: Gesture) => sent.push({ what: g.kind, g }),
  };
  const undo = attach(surface, fwd, () => false);
  return { surface, sent, undo };
}

function finger(type: string, id: number, x: number, y: number, pointerType = "touch") {
  return new PointerEvent(type, {
    pointerId: id,
    pointerType,
    clientX: x,
    clientY: y,
    bubbles: true,
    cancelable: true,
  });
}

let undo = () => {};
afterEach(() => undo());

test("a one-finger tap is one tap record and no pointer records", () => {
  const s = setup();
  undo = s.undo;
  s.surface.dispatchEvent(finger("pointerdown", 7, 40, 50));
  s.surface.dispatchEvent(finger("pointerup", 7, 40, 50));
  s.surface.dispatchEvent(finger("pointerleave", 7, 40, 50));
  expect(s.sent.map((x) => x.what)).toEqual(["tap"]);
  expect(s.sent[0].g).toMatchObject({ fingers: 1, x: 40, y: 50, double: false });
});

test("a pinch with two fingers is sent as pinches", () => {
  const s = setup();
  undo = s.undo;
  s.surface.dispatchEvent(finger("pointerdown", 1, 100, 100));
  s.surface.dispatchEvent(finger("pointerdown", 2, 200, 100));
  s.surface.dispatchEvent(finger("pointermove", 2, 260, 100));
  s.surface.dispatchEvent(finger("pointerup", 1, 100, 100));
  s.surface.dispatchEvent(finger("pointerup", 2, 260, 100));
  expect(s.sent.map((x) => x.what)).toEqual(["gesturePinch"]);
});

test("the mouse and the wheel are forwarded as before", () => {
  const s = setup();
  undo = s.undo;
  s.surface.dispatchEvent(finger("pointerdown", 1, 10, 10, "mouse"));
  s.surface.dispatchEvent(finger("pointermove", 1, 12, 10, "mouse"));
  s.surface.dispatchEvent(finger("pointerup", 1, 12, 10, "mouse"));
  s.surface.dispatchEvent(new WheelEvent("wheel", { deltaY: 3, bubbles: true, cancelable: true }));
  expect(s.sent.map((x) => x.what)).toEqual([
    "pointerdown",
    "pointermove",
    "pointerup",
    "wheel",
  ]);
});

test("WebKit gesture events twist and keep the page from zooming", () => {
  const s = setup();
  undo = s.undo;
  const ev = (type: string, rotation: number) => {
    const e = new Event(type, { bubbles: true, cancelable: true });
    Object.assign(e, { rotation, scale: 1.4, clientX: 300, clientY: 200 });
    s.surface.dispatchEvent(e);
    return e.defaultPrevented;
  };
  expect(ev("gesturestart", 0)).toBe(true);
  expect(ev("gesturechange", 30)).toBe(true);
  expect(ev("gesturechange", 30)).toBe(true);
  expect(ev("gestureend", 30)).toBe(true);
  expect(s.sent.map((x) => x.what)).toEqual(["gestureTwist"]);
  expect(s.sent[0].g).toMatchObject({ x: 300, y: 200 });
  expect((s.sent[0].g as { radians: number }).radians).toBeCloseTo(Math.PI / 6);
});

test("the input bench's wheels still read as a mouse wheel of one pixel", () => {
  for (const i of [1, 4]) {
    const e = syntheticEvent(i, 800, 600) as WheelEvent;
    expect(e.type).toBe("wheel");
    expect(classifyWheel(e)).toBe("zoom");
    expect(Math.abs(e.deltaY) * 16).toBe(1); // the forwarder's 16 px per line
  }
});
