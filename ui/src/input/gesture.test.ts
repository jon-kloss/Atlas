// Run with `pnpm test` (node --test). The wheel reading and the touch
// recogniser, fed with recorded event sequences (#133). There is no
// trackpad or touch screen in the test machines: these sequences stand in.

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  classifyWheel,
  DOUBLE_TAP_MS,
  Gestures,
  TAP_MS,
  WEBKIT_GESTURE_HOLD_MS,
  WebKitGesture,
  type Gesture,
  type WheelFacts,
} from "./gesture.ts";

const PIXEL = 0;
const LINE = 1;
const PAGE = 2;

/**
 * The wheel table. Each row is a kind of event a webview sends, with what
 * the map must do with it (SDD 17.2: a mouse wheel zooms, a trackpad's
 * two-finger scroll moves, a pinch or Ctrl + scroll zooms).
 *
 * | Case | deltaMode | deltaX | deltaY | ctrl | Reading |
 * | --- | --- | --- | --- | --- | --- |
 * | Mouse wheel notch, Firefox-style lines | line | 0 | 3 | no | zoom |
 * | Mouse wheel, page mode | page | 0 | 1 | no | zoom |
 * | Mouse wheel notch, Chromium / WebView2 at 100% | pixel | 0 | 100 | no | zoom |
 * | Mouse wheel notch, Chromium at 125% | pixel | 0 | -125 | no | zoom |
 * | Mouse wheel notch, WebKit (large whole pixels) | pixel | 0 | 120 | no | zoom |
 * | Trackpad scroll, vertical, small | pixel | 0 | 4 | no | pan |
 * | Trackpad scroll, fractional (HiDPI) | pixel | 0 | 2.5 | no | pan |
 * | Trackpad scroll, fast flick, fractional | pixel | 0 | 87.33 | no | pan |
 * | Trackpad scroll, diagonal | pixel | -3 | 7 | no | pan |
 * | Trackpad scroll, sideways only | pixel | 12 | 0 | no | pan |
 * | Trackpad momentum tail | pixel | 0 | 0.5 | no | pan |
 * | Trackpad pinch (Chromium, WebView2, WebKit: ctrlKey set) | pixel | 0 | -3.2 | yes | pinch |
 * | Ctrl + mouse wheel (zooms at the wheel's rate) | pixel | 0 | 100 | yes | zoom |
 * | Ctrl + mouse wheel in lines | line | 0 | 3 | yes | zoom |
 * | Shift + mouse wheel, Chromium (moved to deltaX) | pixel | 100 | 0 | no | zoom (dy 0: nothing, as before) |
 * | Mouse wheel, WebKit macOS, slow (wheelDeltaY 120) | pixel | 0 | -4 | no | zoom |
 * | Trackpad, Chromium macOS (wheelDeltaY = -3 deltaY) | pixel | 0 | 40 | no | pan |
 * | Trackpad pinch with wheelDeltaY = -3 deltaY | pixel | 0 | -3 | yes | pinch |
 * | Synthetic bench wheel (#50), a sixteenth of a line | line | 0 | 0.0625 | no | zoom |
 */
const WHEEL_TABLE: [string, WheelFacts, string][] = [
  ["mouse notch, lines", { deltaMode: LINE, deltaX: 0, deltaY: 3, ctrlKey: false }, "zoom"],
  ["mouse, pages", { deltaMode: PAGE, deltaX: 0, deltaY: 1, ctrlKey: false }, "zoom"],
  ["mouse notch, Chromium 100%", { deltaMode: PIXEL, deltaX: 0, deltaY: 100, ctrlKey: false }, "zoom"],
  ["mouse notch, Chromium 125%", { deltaMode: PIXEL, deltaX: 0, deltaY: -125, ctrlKey: false }, "zoom"],
  ["mouse notch, WebKit", { deltaMode: PIXEL, deltaX: 0, deltaY: 120, ctrlKey: false }, "zoom"],
  ["trackpad, small", { deltaMode: PIXEL, deltaX: 0, deltaY: 4, ctrlKey: false }, "pan"],
  ["trackpad, fractional", { deltaMode: PIXEL, deltaX: 0, deltaY: 2.5, ctrlKey: false }, "pan"],
  ["trackpad, fast flick", { deltaMode: PIXEL, deltaX: 0, deltaY: 87.33, ctrlKey: false }, "pan"],
  ["trackpad, diagonal", { deltaMode: PIXEL, deltaX: -3, deltaY: 7, ctrlKey: false }, "pan"],
  ["trackpad, sideways", { deltaMode: PIXEL, deltaX: 12, deltaY: 0, ctrlKey: false }, "pan"],
  ["trackpad, momentum tail", { deltaMode: PIXEL, deltaX: 0, deltaY: 0.5, ctrlKey: false }, "pan"],
  ["trackpad pinch", { deltaMode: PIXEL, deltaX: 0, deltaY: -3.2, ctrlKey: true }, "pinch"],
  ["Ctrl + mouse wheel", { deltaMode: PIXEL, deltaX: 0, deltaY: 100, ctrlKey: true }, "zoom"],
  ["Ctrl + wheel, lines", { deltaMode: LINE, deltaX: 0, deltaY: 3, ctrlKey: true }, "zoom"],
  ["Shift + mouse wheel, Chromium", { deltaMode: PIXEL, deltaX: 100, deltaY: 0, ctrlKey: false }, "zoom"],
  [
    "mouse, WebKit slow",
    { deltaMode: PIXEL, deltaX: 0, deltaY: -4, ctrlKey: false, wheelDeltaY: 120 },
    "zoom",
  ],
  [
    "trackpad, Chromium macOS",
    { deltaMode: PIXEL, deltaX: 0, deltaY: 40, ctrlKey: false, wheelDeltaY: -120 },
    "pan",
  ],
  [
    "trackpad pinch, wheelDelta",
    { deltaMode: PIXEL, deltaX: 0, deltaY: -3, ctrlKey: true, wheelDeltaY: 9 },
    "pinch",
  ],
  ["bench wheel", { deltaMode: LINE, deltaX: 0, deltaY: 1 / 16, ctrlKey: false }, "zoom"],
];

test("classifyWheel follows the table", () => {
  for (const [name, facts, want] of WHEEL_TABLE) {
    assert.equal(classifyWheel(facts), want, name);
  }
});

type Ev = ["down" | "move" | "up" | "cancel", number, number, number, number];

/** Feeds a recorded sequence `[type, t, id, x, y]`; returns the gestures. */
function play(g: Gestures, events: Ev[]): Gesture[] {
  const out: Gesture[] = [];
  for (const [type, t, id, x, y] of events) {
    const r =
      type === "down"
        ? g.down(t, id, x, y)
        : type === "move"
          ? g.move(t, id, x, y)
          : type === "up"
            ? g.up(t, id, x, y)
            : g.cancel(id);
    if (r) out.push(r);
  }
  return out;
}

const close = (a: number, b: number, eps = 1e-9) => Math.abs(a - b) <= eps;

test("one-finger drag pans, after the tap slop, by the whole movement", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 100, 100],
    ["move", 10, 1, 104, 100], // inside the slop: nothing
    ["move", 20, 1, 115, 100],
    ["move", 30, 1, 120, 90],
    ["up", 40, 1, 120, 90],
  ]);
  assert.deepEqual(out, [
    { kind: "gesturePan", x: 115, y: 100, dx: 15, dy: 0 },
    { kind: "gesturePan", x: 120, y: 90, dx: 5, dy: -10 },
  ]);
});

test("two fingers spreading pinch, about their midpoint", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 100, 200],
    ["down", 5, 2, 200, 200],
    ["move", 20, 2, 230, 200], // spread 130/100: pinch
    ["move", 30, 1, 70, 200], // 160/130
    ["up", 40, 1, 70, 200],
    ["up", 45, 2, 230, 200],
  ]);
  assert.equal(out.length, 2);
  assert.ok(out.every((g) => g.kind === "gesturePinch"));
  const [a, b] = out as Extract<Gesture, { kind: "gesturePinch" }>[];
  assert.ok(close(a.scale, 1.3));
  assert.equal(a.x, 165);
  assert.ok(close(b.scale, 160 / 130));
  assert.ok(close(a.scale * b.scale, 1.6), "the scales multiply to the whole spread");
});

test("two fingers pinching in zoom out", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 0, 0],
    ["down", 0, 2, 200, 0],
    ["move", 20, 2, 100, 0],
  ]);
  assert.equal(out[0].kind, "gesturePinch");
  assert.ok(close((out[0] as { scale: number }).scale, 0.5));
});

test("two fingers turning at a steady spread twist, clockwise positive", () => {
  // Finger 2 swings around finger 1 at radius 100, 20 then 40 degrees
  // clockwise on screen (y grows downwards).
  const at = (deg: number): [number, number] => {
    const r = (deg * Math.PI) / 180;
    return [100 + 100 * Math.cos(r), 100 + 100 * Math.sin(r)];
  };
  const out = play(new Gestures(), [
    ["down", 0, 1, 100, 100],
    ["down", 0, 2, ...at(0)],
    ["move", 20, 2, ...at(20)],
    ["move", 40, 2, ...at(40)],
  ]);
  assert.equal(out.length, 2);
  assert.ok(out.every((g) => g.kind === "gestureTwist"));
  const total = out.reduce((s, g) => s + (g as { radians: number }).radians, 0);
  assert.ok(close(total, (40 * Math.PI) / 180, 1e-9));
  assert.ok((out[0] as { radians: number }).radians > 0);
});

test("two fingers moving up together tilt", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 100, 300],
    ["down", 0, 2, 200, 300],
    ["move", 10, 1, 100, 290], // one finger alone: no lock yet
    ["move", 15, 2, 200, 280], // both 10 and 20 up: below the start
    ["move", 20, 1, 100, 270],
    ["move", 25, 2, 200, 260], // both at least 15 up: tilt
    ["move", 30, 1, 100, 250],
  ]);
  assert.ok(out.length >= 2);
  assert.ok(out.every((g) => g.kind === "gestureTilt"), JSON.stringify(out));
  const total = out.reduce((s, g) => s + (g as { dy: number }).dy, 0);
  // The midpoint went from 300 to 255; the records after the lock carry it
  // from the lock on.
  assert.ok(total < 0);
});

test("a gesture stays locked until a finger lifts", () => {
  const g = new Gestures();
  const out = play(g, [
    ["down", 0, 1, 100, 100],
    ["down", 0, 2, 200, 100],
    ["move", 10, 2, 240, 100], // pinch
    ["move", 20, 2, 240, 160], // turns 56 degrees: still a pinch
  ]);
  assert.ok(out.every((x) => x.kind === "gesturePinch"));
});

test("taps with one, two and three fingers", () => {
  const one = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["move", 50, 1, 53, 62],
    ["up", 100, 1, 53, 62],
  ]);
  assert.deepEqual(one, [{ kind: "tap", x: 50, y: 60, fingers: 1, double: false }]);
  const two = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["down", 20, 2, 120, 60],
    ["up", 120, 1, 50, 60],
    ["up", 130, 2, 120, 60],
  ]);
  assert.deepEqual(two, [{ kind: "tap", x: 120, y: 60, fingers: 2, double: false }]);
  const three = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["down", 10, 2, 120, 60],
    ["down", 20, 3, 190, 60],
    ["up", 150, 3, 190, 60],
    ["up", 160, 1, 50, 60],
    ["up", 170, 2, 120, 60],
  ]);
  assert.equal(three.length, 1);
  assert.equal((three[0] as { fingers: number }).fingers, 3);
});

test("not a tap: too long, or moved", () => {
  assert.deepEqual(
    play(new Gestures(), [
      ["down", 0, 1, 50, 60],
      ["up", TAP_MS + 1, 1, 50, 60],
    ]),
    [],
  );
  const moved = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["move", 50, 1, 70, 60],
    ["up", 100, 1, 70, 60],
  ]);
  assert.ok(moved.every((g) => g.kind === "gesturePan"));
  const cancelled = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["cancel", 50, 1, 50, 60],
  ]);
  assert.deepEqual(cancelled, []);
});

test("double tap: a second tap soon and close; a third starts again", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["up", 80, 1, 50, 60],
    ["down", 200, 1, 55, 62],
    ["up", 260, 1, 55, 62],
    ["down", 400, 1, 55, 62],
    ["up", 450, 1, 55, 62],
  ]);
  assert.deepEqual(
    out.map((g) => (g as { double: boolean }).double),
    [false, true, false],
  );
  const late = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["up", 80, 1, 50, 60],
    ["down", 80 + DOUBLE_TAP_MS + 1, 1, 50, 60],
    ["up", 80 + DOUBLE_TAP_MS + 50, 1, 50, 60],
  ]);
  assert.deepEqual(
    late.map((g) => (g as { double: boolean }).double),
    [false, false],
  );
  const far = play(new Gestures(), [
    ["down", 0, 1, 50, 60],
    ["up", 80, 1, 50, 60],
    ["down", 200, 1, 150, 60],
    ["up", 260, 1, 150, 60],
  ]);
  assert.deepEqual(
    far.map((g) => (g as { double: boolean }).double),
    [false, false],
  );
});

test("the finger left after a pinch does not pan", () => {
  const out = play(new Gestures(), [
    ["down", 0, 1, 100, 100],
    ["down", 0, 2, 200, 100],
    ["up", 300, 2, 200, 100],
    ["move", 320, 1, 160, 100],
    ["up", 340, 1, 160, 100],
  ]);
  assert.deepEqual(out, []);
});

test("unknown pointers are ignored", () => {
  const g = new Gestures();
  // A capture lost after the lift (every pointerup) keeps the double tap.
  const out = play(g, [
    ["down", 0, 1, 50, 60],
    ["up", 80, 1, 50, 60],
    ["cancel", 80, 1, 50, 60],
    ["down", 200, 1, 50, 60],
    ["up", 260, 1, 50, 60],
  ]);
  assert.deepEqual(
    out.map((t) => (t as { double: boolean }).double),
    [false, true],
  );
  assert.equal(g.move(0, 9, 1, 1), null);
  assert.equal(g.up(0, 9, 1, 1), null);
  assert.equal(g.count, 0);
});

// A macOS trackpad pinch in WKWebView: gesturestart, then gesturechange
// with `scale` since the start, then gestureend, and no wheel at all
// (WebKit `WebViewImpl::magnifyWithEvent`, #398).
test("a WebKit pinch (gesture events only) zooms about the fingers", () => {
  const w = new WebKitGesture();
  w.start(0);
  // Under the lock threshold: nothing yet.
  assert.equal(w.change(16, 100, 50, 1.05, 0.5), null);
  const a = w.change(32, 100, 50, 1.2, 1);
  const b = w.change(48, 102, 51, 1.5, 2);
  const c = w.change(64, 102, 51, 1.5, 2);
  const d = w.change(80, 102, 51, 1.2, 30);
  w.end();
  // The first record covers what the threshold held back; later ones the
  // change since the last record. Locked to a pinch, rotation is ignored.
  assert.ok(a && a.kind === "gesturePinch" && close(a.scale, 1.2));
  assert.deepEqual([a.x, a.y], [100, 50]);
  assert.ok(b && b.kind === "gesturePinch" && close(b.scale, 1.25));
  assert.equal(c, null);
  assert.ok(d && d.kind === "gesturePinch" && close(d.scale, 0.8));
  // Product of the records is the gesture's whole scale.
  assert.ok(close(a.scale * b.scale * d.scale, 1.2));
  // Pinching in locks too.
  w.start(100);
  const e = w.change(116, 0, 0, 0.85, 0);
  assert.ok(e && e.kind === "gesturePinch" && close(e.scale, 0.85));
  // Bad numbers send nothing.
  assert.equal(w.change(132, 0, 0, NaN, NaN), null);
  assert.equal(w.change(148, 0, 0, 0, 0), null);
});

test("a WebKit twist locks to a twist and sends rotation by the change", () => {
  const w = new WebKitGesture();
  w.start(0);
  assert.equal(w.change(16, 10, 20, 1.02, 5), null);
  const a = w.change(32, 10, 20, 1.02, 15);
  const b = w.change(48, 10, 20, 1.5, 15);
  const c = w.change(64, 10, 20, 1.5, 5);
  assert.ok(a && a.kind === "gestureTwist" && close(a.radians, (15 * Math.PI) / 180));
  assert.equal(b, null); // locked to a twist: scale is ignored
  assert.ok(c && c.kind === "gestureTwist" && close(c.radians, (-10 * Math.PI) / 180));
  w.start(100);
  const d = w.change(116, 0, 0, 1, -12);
  assert.ok(d && d.kind === "gestureTwist" && close(d.radians, (-12 * Math.PI) / 180));
});

test("a Chromium pinch (Ctrl wheel only) is a pinch and is never dropped", () => {
  const w = new WebKitGesture();
  const cls = classifyWheel({ deltaX: 0, deltaY: -2.5, deltaMode: PIXEL, ctrlKey: true });
  assert.equal(cls, "pinch");
  for (const t of [0, 16, 32, 5000]) assert.equal(w.dropsWheel(t, cls), false);
});

test("both at once: Ctrl wheels during a WebKit gesture are dropped", () => {
  const w = new WebKitGesture();
  w.start(1000);
  assert.ok(w.change(1016, 0, 0, 1.2, 0));
  // A pinch-class wheel in the gesture is dropped: one zoom source.
  assert.equal(w.dropsWheel(1020, "pinch"), true);
  // A mouse wheel or a two-finger scroll still goes through.
  assert.equal(w.dropsWheel(1020, "zoom"), false);
  assert.equal(w.dropsWheel(1020, "pan"), false);
  // Wheels in the pinch keep the hold while the fingers rest.
  assert.equal(w.dropsWheel(1020 + WEBKIT_GESTURE_HOLD_MS, "pinch"), true);
  assert.equal(w.dropsWheel(1020 + 2 * WEBKIT_GESTURE_HOLD_MS, "pinch"), true);
  w.end();
  assert.equal(w.dropsWheel(3000, "pinch"), false);
  // A gesture whose end never came stops holding wheels after a while.
  w.start(5000);
  w.change(5016, 0, 0, 1.2, 0);
  assert.equal(w.dropsWheel(5016 + WEBKIT_GESTURE_HOLD_MS + 1, "pinch"), false);
});

test("a WebKit gesture locked to a twist lets Ctrl wheels zoom", () => {
  const w = new WebKitGesture();
  w.start(0);
  assert.ok(w.change(16, 0, 0, 1, 20));
  assert.equal(w.dropsWheel(20, "pinch"), false);
});

test("a WebKit gesture's end clears its lock and scale for the next", () => {
  const w = new WebKitGesture();
  w.start(0);
  assert.ok(w.change(16, 0, 0, 1.5, 0));
  w.end();
  // Next gesture's first change is measured from 1, not from 1.5.
  assert.equal(w.change(100, 0, 0, 1.05, 0), null);
  const a = w.change(116, 0, 0, 1.2, 0);
  assert.ok(a && a.kind === "gesturePinch" && close(a.scale, 1.2));
});
