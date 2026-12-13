import { test } from "node:test";
import assert from "node:assert/strict";
import {
  atNorth,
  clampTo,
  clipFrame,
  dragCentre,
  fitTransform,
  headingDegrees,
  inPolygon,
  miniToWorld,
  needleAngle,
  nudge,
  perFrame,
  worldToMini,
  type Bounds,
  type Vec,
} from "./geometry.ts";

const bounds: Bounds = [-450, -300, 450, 300];
const near = (a: readonly number[], b: readonly number[], eps = 1e-9) =>
  a.forEach((v, i) => assert.ok(Math.abs(v - b[i]) < eps, `${a} vs ${b}`));

test("the city fits the canvas, north up and centred", () => {
  const fit = fitTransform(bounds, 208, 128, 4);
  // 900 by 600 into 200 by 120: limited by height.
  assert.equal(fit.scale, 120 / 600);
  near(worldToMini(fit, [0, 0]), [104, 64]);
  const [west, north] = worldToMini(fit, [-450, 300]);
  const [east, south] = worldToMini(fit, [450, -300]);
  assert.ok(north < south && west < east, "north is up");
  near([north, south], [4, 124]);
});

test("worldToMini and miniToWorld are inverse", () => {
  const fit = fitTransform(bounds, 240, 140);
  for (const p of [[0, 0], [123.5, -77], [-450, 300]] as Vec[]) near(miniToWorld(fit, worldToMini(fit, p)), p, 1e-9);
});

test("an empty city does not divide by zero", () => {
  const fit = fitTransform([5, 5, 5, 5], 100, 100);
  assert.ok(Number.isFinite(fit.scale) && Number.isFinite(fit.ox) && Number.isFinite(fit.oy));
  near(worldToMini(fit, [5, 5]), [50, 50]);
});

// The view frame of CameraSummary: bottom-left, bottom-right, top-right, top-left.
const frameAt = (heading: number): Vec[] => {
  const half = 100;
  const corners: Vec[] = [[-half, -half], [half, -half], [half, half], [-half, half]]; // screen frame
  const c = Math.cos(heading);
  const s = Math.sin(heading);
  // The camera looks along `heading` clockwise from north: the screen's up is that bearing.
  return corners.map(([x, y]) => [x * c + y * s, -x * s + y * c] as Vec);
};

test("the frame polygon follows the camera's frame for headings 0 and 90 degrees", () => {
  const fit = fitTransform(bounds, 240, 160);
  for (const heading of [0, Math.PI / 2]) {
    const frame = frameAt(heading);
    const poly = clipFrame(frame, bounds, 50);
    assert.equal(poly.length, 4, "wholly inside: unchanged");
    poly.forEach((p, i) => near(p, frame[i]));
    const px = poly.map((p) => worldToMini(fit, p));
    // Every corner lands where the transform puts the world point.
    px.forEach((p, i) => near(miniToWorld(fit, p), frame[i], 1e-9));
  }
  // At 0 the top edge is north of the bottom edge.
  const f0 = frameAt(0);
  assert.ok(f0[3][1] > f0[0][1]);
  // Looking east, the screen's up is east and its left is north.
  const f90 = frameAt(Math.PI / 2);
  near(f90[3], [100, 100], 1e-9);
  near(f90[2], [100, -100], 1e-9);
});

test("a frame running to the horizon is cut to the city plus a margin", () => {
  const far: Vec[] = [[-100, -100], [100, -100], [90000, 90000], [-90000, 90000]];
  const poly = clipFrame(far, bounds, 50);
  assert.ok(poly.length >= 4);
  for (const [x, y] of poly) assert.ok(x >= -500 - 1e-9 && x <= 500 + 1e-9 && y >= -350 - 1e-9 && y <= 350 + 1e-9, `${x},${y}`);
});

test("a frame wholly outside, or with a broken corner, gives nothing", () => {
  assert.deepEqual(clipFrame([[1000, 1000], [1100, 1000], [1100, 1100], [1000, 1100]], bounds, 10), []);
  assert.deepEqual(clipFrame([[NaN, 0], [1, 0], [1, 1], [0, 1]], bounds, 10), []);
});

test("inPolygon tells inside from outside", () => {
  const sq: Vec[] = [[0, 0], [10, 0], [10, 10], [0, 10]];
  assert.ok(inPolygon(sq, [5, 5]));
  assert.ok(!inPolygon(sq, [15, 5]));
  assert.ok(!inPolygon([], [0, 0]));
});

test("dragging keeps the grab point under the pointer, and stays in the city", () => {
  // Grabbed 10 east of the centre: the centre follows 10 west of the pointer.
  near(dragCentre(bounds, [100, 50], [10, 0]), [90, 50]);
  // A press outside the frame has no offset: the centre goes to the pointer.
  near(dragCentre(bounds, [-20, 30], [0, 0]), [-20, 30]);
  near(dragCentre(bounds, [9999, -9999], [0, 0]), [450, -300]);
  near(clampTo(bounds, [0, 0]), [0, 0]);
});

test("arrow keys move the view one step, north up, held in the city", () => {
  const step = 900 / 20;
  near(nudge(bounds, [0, 0], "ArrowUp"), [0, step]);
  near(nudge(bounds, [0, 0], "ArrowLeft"), [-step, 0]);
  near(nudge(bounds, [0, 0], "ArrowRight", true), [4 * step, 0]);
  near(nudge(bounds, [440, 0], "ArrowRight", true), [450, 0]);
});

test("the needle turns against the heading, and the degrees wrap", () => {
  assert.equal(needleAngle(0), 0);
  near([needleAngle(Math.PI / 2)], [-Math.PI / 2]);
  assert.equal(needleAngle(NaN), 0);
  assert.equal(headingDegrees(-Math.PI / 2), 270);
  assert.equal(headingDegrees(2 * Math.PI), 0);
  assert.ok(atNorth(0) && atNorth(2 * Math.PI) && atNorth(0.001));
  assert.ok(!atNorth(0.05) && !atNorth(Math.PI));
});

test("perFrame sends once per frame with the latest value", () => {
  const frames: (() => void)[] = [];
  const got: number[] = [];
  const send = perFrame<number>((v) => got.push(v), (run) => frames.push(run));
  send(1);
  send(2);
  send(3);
  assert.equal(frames.length, 1);
  frames.shift()!();
  assert.deepEqual(got, [3]);
  send(4);
  assert.equal(frames.length, 1);
  frames.shift()!();
  assert.deepEqual(got, [3, 4]);
});
