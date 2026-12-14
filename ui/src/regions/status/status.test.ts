import assert from "node:assert/strict";
import { test } from "node:test";
import type { IndexState, Links, RepoInfo } from "../../api/bindings.ts";
import {
  activeNotices,
  formatCount,
  frameRateLabel,
  problemsLabel,
  statusLine,
  visibleWindow,
} from "./status.ts";

const base: IndexState = { phase: "noRepo", stage: null, done: 0, total: null, parseProblems: 0, error: null };
const repo = (git: RepoInfo["git"] = "full"): RepoInfo => ({ name: "r", branch: "main", rootLabel: "~/r", levels: [], git });

test("numbers have thousands separators on every machine", () => {
  assert.equal(formatCount(0), "0");
  assert.equal(formatCount(1234), "1,234");
  assert.equal(formatCount(1_000_000), "1,000,000");
});

test("indexing names the stage as it appears on screen, with a count", () => {
  const line = statusLine({ ...base, phase: "indexing", stage: "parse", done: 1234, total: 5678 }, repo());
  assert.equal(line.kind, "indexing");
  assert.equal(line.text, "Indexing: floors, 1,234 of 5,678");
  assert.equal(
    statusLine({ ...base, phase: "indexing", stage: "walk", done: 12, total: null }, repo()).text,
    "Indexing: ground and plots, 12",
  );
  assert.equal(statusLine({ ...base, phase: "indexing", stage: "place" }, repo()).text, "Indexing: buildings");
  assert.equal(statusLine({ ...base, phase: "indexing" }, repo()).text, "Indexing");
});

test("a moving count does not change what is announced", () => {
  const at = (done: number) =>
    statusLine({ ...base, phase: "indexing", stage: "parse", done, total: 100 }, repo());
  assert.notEqual(at(1).text, at(2).text);
  assert.equal(at(1).announce, at(2).announce);
  const next = statusLine({ ...base, phase: "indexing", stage: "place", done: 1, total: 100 }, repo());
  assert.notEqual(at(1).announce, next.announce);
});

test("ready shows the file count; updating, error and no repository have words", () => {
  assert.equal(statusLine({ ...base, phase: "ready", done: 5678 }, repo()).text, "Ready: 5,678 files");
  assert.equal(statusLine({ ...base, phase: "ready", done: 1 }, repo()).text, "Ready: 1 file");
  assert.equal(statusLine({ ...base, phase: "ready" }, repo()).text, "Ready");
  assert.equal(statusLine({ ...base, phase: "updating", done: 9 }, repo()).kind, "updating");
  assert.equal(statusLine({ ...base, phase: "updating" }, repo()).text, "Updating");
  assert.equal(statusLine({ ...base, phase: "error" }, repo()).text, "Index error");
  assert.equal(statusLine(base, null).text, "No repository open");
});

test("connections: resolve and measure are stages, and ready says when they are updating (#422)", () => {
  const stage = (stage: IndexState["stage"], done = 0, total: number | null = null) =>
    statusLine({ ...base, phase: "indexing", stage, done, total }, repo()).text;
  assert.equal(stage("resolve", 30, 120), "Indexing: connections, 30 of 120");
  assert.equal(stage("measure"), "Indexing: heights");
  const links = (phase: Links["phase"]): Links => ({ phase, measuresCurrent: false, generation: 1, nodes: [], more: false });
  const ready = { ...base, phase: "ready" as const, done: 120 };
  const updating = statusLine(ready, repo(), links("updating"));
  assert.equal(updating.text, "Ready: 120 files, updating connections");
  assert.equal(updating.kind, "ready");
  assert.equal(updating.announce, "Updating connections");
  for (const phase of ["off", "ready", "resolving"] as const) {
    assert.equal(statusLine(ready, repo(), links(phase)).text, "Ready: 120 files");
  }
  assert.equal(statusLine({ ...ready, done: 0 }, repo(), links("updating")).text, "Ready");
});

test("the problem count is singular for one and absent for none", () => {
  assert.equal(problemsLabel(0), null);
  assert.equal(problemsLabel(1), "1 parse problem");
  assert.equal(problemsLabel(12), "12 parse problems");
  assert.equal(problemsLabel(50_000), "50,000 parse problems");
});

test("the frame rate is whole frames", () => {
  assert.equal(frameRateLabel(59.6), "60 fps");
  assert.equal(frameRateLabel(30.2), "30 fps");
});

test("notices: error first, not-git only once indexing has begun, low power", () => {
  const ready = { ...base, phase: "ready" as const };
  assert.deepEqual(activeNotices(ready, repo(), false), []);
  assert.deepEqual(activeNotices(ready, repo("shallow"), false), []);
  assert.deepEqual(activeNotices(ready, repo("none"), false), ["not-git"]);
  assert.deepEqual(activeNotices({ ...base, phase: "indexing" }, repo("none"), false), []);
  assert.deepEqual(activeNotices(ready, repo(), true), ["low-power"]);
  assert.deepEqual(
    activeNotices({ ...base, phase: "error", error: { message: "m", logPath: null } }, repo("none"), true),
    ["index-error", "not-git", "low-power"],
  );
  assert.deepEqual(activeNotices(base, null, false), []);
});

test("the window draws a bounded number of rows however long the list is", () => {
  for (const total of [0, 1, 10, 50_000, 1_000_000]) {
    for (const top of [0, 1, 1000, 1e12]) {
      const w = visibleWindow(total, top, 280, 28);
      assert.ok(w.end - w.first <= Math.ceil(280 / 28) + 1 + 2 * 4, `${total} ${top}`);
      assert.ok(w.first >= 0 && w.end <= total && w.first <= w.end);
      assert.equal(w.height, total * 28);
    }
  }
});

test("the window follows the scroll position and ends at the last row", () => {
  const w = visibleWindow(50_000, 28 * 1000, 280, 28);
  assert.equal(w.first, 996);
  assert.equal(w.end, 1014);
  assert.equal(w.offset, 996 * 28);
  const last = visibleWindow(50_000, 1e12, 280, 28);
  assert.equal(last.end, 50_000);
  assert.ok(last.first < 50_000 && last.first > 49_970);
  assert.deepEqual(visibleWindow(3, 0, 280, 28), { first: 0, end: 3, offset: 0, height: 84 });
});
