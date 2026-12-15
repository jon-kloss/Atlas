// The tour's state, what it records and what each stop asks of the map (#367).
import test from "node:test";
import assert from "node:assert/strict";
import type { FirstOpen, NodeRef, TourStop } from "../api/bindings.ts";
import { TOUR_FEATURES } from "./features.ts";
import { FIRST_VIEW_MARKS, inFirstViewLens } from "./firstView.ts";
import {
  TOUR_OFF,
  arrivalLevel,
  cameraFor,
  finishes,
  focusIds,
  minutesFor,
  offerFor,
  recordAfter,
  shownHandoffs,
  step,
  type TourState,
} from "./tour.ts";

const file: NodeRef = { id: "0000000000000081", kind: "file", name: "main.rs", path: "app/src/main.rs" };
const unit: NodeRef = { id: "0000000000000070", kind: "unit", name: "app", path: "app" };
const stop = (over: Partial<TourStop> = {}): TourStop => ({
  kind: "frontDoor",
  camera: [file],
  focus: [file, unit, file],
  lines: ["Starts here."],
  handoffs: [{ feature: "code", node: file }, { feature: "blastRadius", node: file }, { feature: "map" }],
  missing: null,
  ...over,
});
const seen = (over: Partial<FirstOpen> = {}): FirstOpen => ({ firstViewDone: true, tour: "notStarted", stop: 0, ...over });

test("next and back move through the stops; next on the last ends the tour", () => {
  let s: TourState = step(TOUR_OFF, { kind: "start" }, 6);
  assert.deepEqual(s, { status: "running", stop: 0 });
  assert.deepEqual(step(s, { kind: "back" }, 6), s, "back on the first stop stays");
  for (let i = 1; i < 6; i++) {
    s = step(s, { kind: "next" }, 6);
    assert.deepEqual(s, { status: "running", stop: i });
  }
  assert.ok(finishes(s, { kind: "next" }, 6));
  assert.deepEqual(step(s, { kind: "next" }, 6), TOUR_OFF);
  assert.deepEqual(step({ status: "running", stop: 3 }, { kind: "back" }, 6), { status: "running", stop: 2 });
});

test("explore pauses at the stop and return takes it up again; close ends it", () => {
  const paused = step({ status: "running", stop: 2 }, { kind: "explore" }, 6);
  assert.deepEqual(paused, { status: "paused", stop: 2 });
  assert.deepEqual(step(paused, { kind: "next" }, 6), paused, "next does nothing while paused");
  assert.deepEqual(step(paused, { kind: "return" }, 6), { status: "running", stop: 2 });
  assert.deepEqual(step(paused, { kind: "close" }, 6), TOUR_OFF);
  assert.deepEqual(step({ status: "paused", stop: 9 }, { kind: "return" }, 6), { status: "running", stop: 5 }, "a stale stop is clamped");
  assert.deepEqual(step({ status: "running", stop: 1 }, { kind: "next" }, 0), TOUR_OFF, "no stops, no tour");
});

test("what is recorded: skipped, paused at a stop, done", () => {
  assert.equal(recordAfter(seen(), TOUR_OFF, { kind: "close" }, 6).tour, "skipped");
  assert.deepEqual(recordAfter(seen(), TOUR_OFF, { kind: "start" }, 6), seen({ tour: "paused", stop: 0 }));
  assert.deepEqual(recordAfter(seen(), { status: "running", stop: 2 }, { kind: "next" }, 6), seen({ tour: "paused", stop: 3 }));
  assert.deepEqual(recordAfter(seen(), { status: "running", stop: 4 }, { kind: "close" }, 6), seen({ tour: "paused", stop: 4 }));
  assert.deepEqual(recordAfter(seen(), { status: "running", stop: 5 }, { kind: "next" }, 6), seen({ tour: "done", stop: 0 }));
  // Taken again after it was done, it stays done.
  assert.equal(recordAfter(seen({ tour: "done" }), TOUR_OFF, { kind: "start" }, 6).tour, "done");
  assert.equal(recordAfter(seen({ tour: "done" }), { status: "running", stop: 1 }, { kind: "close" }, 6).tour, "done");
});

test("the offer: start before anything, return when paused, again afterwards, none while running", () => {
  assert.equal(offerFor(null, TOUR_OFF), null);
  assert.equal(offerFor(seen(), TOUR_OFF), "start");
  assert.equal(offerFor(seen({ tour: "paused", stop: 3 }), TOUR_OFF), "return");
  assert.equal(offerFor(seen({ tour: "done" }), TOUR_OFF), "again");
  assert.equal(offerFor(seen({ tour: "skipped" }), TOUR_OFF), "again");
  assert.equal(offerFor(seen({ tour: "done" }), { status: "paused", stop: 1 }), "return");
  assert.equal(offerFor(seen(), { status: "running", stop: 0 }), null);
});

test("a stop frames its first camera node at Files, or the whole city", () => {
  assert.deepEqual(cameraFor(stop()), { kind: "flyTo", target: { node: file.id, level: "files" } });
  assert.deepEqual(cameraFor(stop({ camera: [unit] })), { kind: "flyTo", target: { node: unit.id, level: null } });
  assert.deepEqual(cameraFor(stop({ camera: [] })), { kind: "fitAll" });
  assert.equal(arrivalLevel(file), "files");
  assert.deepEqual(focusIds(stop()), [file.id], "files once each; a district lights nothing");
  assert.deepEqual(focusIds(stop({ focus: [unit] })), []);
});

test("only hand-offs to features in this build are shown", () => {
  assert.deepEqual(
    shownHandoffs(stop()).map((h) => h.feature),
    ["code", "blastRadius", "map"],
  );
  assert.equal(TOUR_FEATURES.search, false);
  const none = { ...TOUR_FEATURES, blastRadius: false };
  assert.deepEqual(
    shownHandoffs(stop(), none).map((h) => h.feature),
    ["code", "map"],
  );
  const all = Object.fromEntries(Object.keys(TOUR_FEATURES).map((k) => [k, true])) as typeof TOUR_FEATURES;
  assert.equal(shownHandoffs(stop(), all).length, 3);
});

test("six stops take about three minutes", () => {
  assert.equal(minutesFor(6), 3);
  assert.equal(minutesFor(1), 1);
});

test("the first view: the Structure lens; marks not in the app yet are off", () => {
  assert.equal(inFirstViewLens("structure"), true);
  assert.equal(inFirstViewLens("size"), false);
  assert.equal(FIRST_VIEW_MARKS.districtNames, true);
  assert.equal(FIRST_VIEW_MARKS.highways, false);
  assert.equal(FIRST_VIEW_MARKS.landmarkLabels, false);
});
