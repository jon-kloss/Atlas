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

/** Dispatches a WebKit gesture event; returns whether it was prevented. */
function gesture(el: HTMLElement, type: string, scale: number, rotation: number) {
  const e = new Event(type, { bubbles: true, cancelable: true });
  Object.assign(e, { rotation, scale, clientX: 300, clientY: 200 });
  el.dispatchEvent(e);
  return e.defaultPrevented;
}

/** A pinch as Chromium sends it. happy-dom drops `ctrlKey` from the init. */
function ctrlWheel(deltaY: number) {
  const e = new WheelEvent("wheel", { deltaY, ctrlKey: true, bubbles: true, cancelable: true });
  Object.defineProperty(e, "ctrlKey", { value: true });
  return e;
}

test("WebKit gesture events twist and keep the page from zooming", () => {
  const s = setup();
  undo = s.undo;
  expect(gesture(s.surface, "gesturestart", 1, 0)).toBe(true);
  expect(gesture(s.surface, "gesturechange", 1, 30)).toBe(true);
  expect(gesture(s.surface, "gesturechange", 1, 30)).toBe(true);
  expect(gesture(s.surface, "gestureend", 1, 30)).toBe(true);
  expect(s.sent.map((x) => x.what)).toEqual(["gestureTwist"]);
  expect(s.sent[0].g).toMatchObject({ x: 300, y: 200 });
  expect((s.sent[0].g as { radians: number }).radians).toBeCloseTo(Math.PI / 6);
});

// #398: WKWebView on macOS sends a trackpad pinch only as gesture events.
test("a WebKit pinch (gesture events only) is sent as pinches", () => {
  const s = setup();
  undo = s.undo;
  gesture(s.surface, "gesturestart", 1, 0);
  gesture(s.surface, "gesturechange", 1.2, 0);
  gesture(s.surface, "gesturechange", 1.5, 0);
  gesture(s.surface, "gestureend", 1.6, 0);
  expect(s.sent.map((x) => x.what)).toEqual(["gesturePinch", "gesturePinch", "gesturePinch"]);
  expect(s.sent[0].g).toMatchObject({ x: 300, y: 200 });
  expect((s.sent[0].g as { scale: number }).scale).toBeCloseTo(1.2);
  expect((s.sent[1].g as { scale: number }).scale).toBeCloseTo(1.25);
  // The end's final step is not lost.
  expect((s.sent[2].g as { scale: number }).scale).toBeCloseTo(1.6 / 1.5);
});

test("a gesture that starts while a finger touches still resets the state", () => {
  const s = setup();
  undo = s.undo;
  gesture(s.surface, "gesturestart", 1, 0);
  gesture(s.surface, "gesturechange", 1.5, 0);
  gesture(s.surface, "gestureend", 1.5, 0);
  s.surface.dispatchEvent(finger("pointerdown", 1, 10, 10));
  gesture(s.surface, "gesturestart", 1, 0);
  s.surface.dispatchEvent(finger("pointerup", 1, 400, 10));
  gesture(s.surface, "gesturechange", 1.05, 0);
  gesture(s.surface, "gesturechange", 1.2, 0);
  const pinches = s.sent.filter((x) => x.what === "gesturePinch");
  expect(pinches.length).toBe(2);
  expect((pinches[1].g as { scale: number }).scale).toBeCloseTo(1.2);
});

test("a Chromium pinch (Ctrl wheel only) is forwarded as a wheel", () => {
  const s = setup();
  undo = s.undo;
  s.surface.dispatchEvent(ctrlWheel(-2.5));
  s.surface.dispatchEvent(ctrlWheel(-3));
  expect(s.sent.map((x) => x.what)).toEqual(["wheel", "wheel"]);
  expect(classifyWheel(ctrlWheel(-2.5))).toBe("pinch");
});

test("a pinch sent both ways zooms once: Ctrl wheels in a gesture are dropped", () => {
  const s = setup();
  undo = s.undo;
  gesture(s.surface, "gesturestart", 1, 0);
  s.surface.dispatchEvent(ctrlWheel(-2.5));
  gesture(s.surface, "gesturechange", 1.2, 0);
  s.surface.dispatchEvent(ctrlWheel(-2.5));
  // A plain scroll in the gesture still pans.
  s.surface.dispatchEvent(new WheelEvent("wheel", { deltaX: 1.5, deltaY: 2.5, bubbles: true }));
  gesture(s.surface, "gestureend", 1.2, 0);
  s.surface.dispatchEvent(ctrlWheel(-2.5));
  expect(s.sent.map((x) => x.what)).toEqual(["gesturePinch", "wheel", "wheel"]);
});

test("the input bench's wheels still read as a mouse wheel of one pixel", () => {
  for (const i of [1, 4]) {
    const e = syntheticEvent(i, 800, 600) as WheelEvent;
    expect(e.type).toBe("wheel");
    expect(classifyWheel(e)).toBe("zoom");
    expect(Math.abs(e.deltaY) * 16).toBe(1); // the forwarder's 16 px per line
  }
});
