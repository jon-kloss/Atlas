import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import {
  DEFAULT_WIDTH,
  MIN_WIDTH,
  clampWidth,
  createFrameSender,
  mapInsets,
  maxWidth,
  overlaysMap,
  sameInsets,
  widthAfterKey,
  widthFromPointer,
} from "./inspectorSize.ts";
import { keyGoesToMap } from "../input/keyRule.ts";

test("the inspector overlays the map below 1200 px, not at 1200", () => {
  assert.equal(overlaysMap(1199), true);
  assert.equal(overlaysMap(1024), true);
  assert.equal(overlaysMap(1200), false);
  assert.equal(overlaysMap(2560), false);
});

test("the width stays between 320 and half the window", () => {
  assert.equal(DEFAULT_WIDTH, 420);
  assert.equal(clampWidth(420, 1280), 420);
  assert.equal(clampWidth(100, 1280), 320);
  assert.equal(clampWidth(900, 1280), 640);
  assert.equal(clampWidth(900, 2560), 900);
  assert.equal(clampWidth(419.6, 1280), 420);
  // A window under 640 wide cannot happen (minimum 1024) but must not invert the range.
  assert.equal(maxWidth(500), MIN_WIDTH);
  assert.equal(clampWidth(420, 500), MIN_WIDTH);
  assert.equal(clampWidth(Number.NaN, 1280), 420);
  assert.equal(clampWidth(Number.POSITIVE_INFINITY, 1280), 420);
  assert.equal(clampWidth(420, Number.NaN), MIN_WIDTH);
});

test("at 1024 the default width is within half the window", () => {
  assert.equal(maxWidth(1024), 512);
  assert.equal(clampWidth(420, 1024), 420);
});

test("insets carry the inspector width at 1200 and wider, and zero below or when collapsed", () => {
  assert.deepEqual(mapInsets(1280, 420, false), { left: 0, top: 0, right: 420, bottom: 0 });
  assert.deepEqual(mapInsets(1200, 420, false).right, 420);
  assert.equal(mapInsets(1199, 420, false).right, 0);
  assert.equal(mapInsets(1024, 420, false).right, 0);
  assert.equal(mapInsets(2560, 420, true).right, 0);
  // The inset is the clamped width, the one drawn.
  assert.equal(mapInsets(1280, 900, false).right, 640);
  assert.equal(sameInsets(mapInsets(1280, 420, false), mapInsets(1300, 420, false)), true);
  assert.equal(sameInsets(mapInsets(1280, 420, false), mapInsets(1280, 421, false)), false);
});

test("a drag on the left edge sets the width from the window's right edge", () => {
  assert.equal(widthFromPointer(860, 1280), 420);
  assert.equal(widthFromPointer(1200, 1280), 320);
  assert.equal(widthFromPointer(0, 1280), 640);
});

test("the handle's keys: arrows by 16, shift by 64, Home and End, others ignored", () => {
  assert.equal(widthAfterKey("ArrowLeft", false, 420, 1280), 436);
  assert.equal(widthAfterKey("ArrowRight", false, 420, 1280), 404);
  assert.equal(widthAfterKey("ArrowLeft", true, 420, 1280), 484);
  assert.equal(widthAfterKey("ArrowRight", false, 320, 1280), 320);
  assert.equal(widthAfterKey("ArrowLeft", false, 640, 1280), 640);
  assert.equal(widthAfterKey("Home", false, 420, 1280), 320);
  assert.equal(widthAfterKey("End", false, 420, 1280), 640);
  assert.equal(widthAfterKey("a", false, 420, 1280), null);
});

test("the frame sender sends once per frame, the last value, and never a repeat", () => {
  const sent: number[] = [];
  const frames: Array<() => void> = [];
  const send = createFrameSender<number>(
    (v) => sent.push(v),
    (a, b) => a === b,
    (run) => frames.push(run),
  );
  send(1);
  send(2);
  send(3);
  assert.equal(frames.length, 1, "one frame requested for three changes");
  assert.deepEqual(sent, []);
  frames.shift()?.();
  assert.deepEqual(sent, [3]);
  // The same value again: a frame runs, nothing is sent.
  send(3);
  frames.shift()?.();
  assert.deepEqual(sent, [3]);
  // The end of a drag, set between frames, still goes out.
  send(4);
  frames.shift()?.();
  assert.deepEqual(sent, [3, 4]);
});

test("keys go to the map only from the surface or the body", () => {
  const surface = {};
  const body = {};
  const html = {};
  const where = { surface, body, others: [html] };
  assert.equal(keyGoesToMap(surface, where), true);
  assert.equal(keyGoesToMap(body, where), true);
  assert.equal(keyGoesToMap(html, where), true);
  // A button in a panel, an input, anything else with focus.
  assert.equal(keyGoesToMap({}, where), false);
  assert.equal(keyGoesToMap(null, where), false);
  assert.equal(keyGoesToMap(undefined, where), false);
});

test("layout.css: the container takes no pointer events and each region does", () => {
  const css = readFileSync(new URL("./layout.css", import.meta.url), "utf8");
  const rule = (selector: string) => {
    const m = css.match(new RegExp(`(?:^|\\n)${selector.replace(/[.]/g, "\\.")}\\s*\\{([^}]*)\\}`));
    assert.ok(m, `no rule for ${selector}`);
    return m[1];
  };
  assert.match(rule(".regions"), /pointer-events:\s*none/);
  assert.match(rule(".region"), /pointer-events:\s*auto/);
  assert.doesNotMatch(css, /backdrop-filter\s*:/);
});

test("a docked drag measures from where it started", async () => {
  const { widthFromDrag } = await import("./inspectorSize.ts");
  // 60 px to the left of the start: 60 px wider.
  assert.equal(widthFromDrag(420, 1000, 940, 3200), 480);
  assert.equal(widthFromDrag(420, 1000, 1200, 3200), 320, "never under the minimum");
  assert.equal(widthFromDrag(420, 1000, -5000, 3200), 1600, "never over the maximum");
  assert.equal(widthFromDrag(Number.NaN, 1000, 1000, 3200), 420);
});
