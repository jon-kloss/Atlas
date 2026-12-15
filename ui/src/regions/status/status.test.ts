import assert from "node:assert/strict";
import { test } from "node:test";
import type { History, IndexState, Links, RepoInfo, ScipStatus } from "../../api/bindings.ts";
import {
  activeNotices,
  formatCount,
  frameRateLabel,
  historyDate,
  historyIsShort,
  problemsLabel,
  scipLabel,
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

test("ready says while connections are found, followed or measured (#422)", () => {
  const links = (phase: Links["phase"], measuresCurrent = false): Links => ({
    phase,
    measuresCurrent,
    generation: 1,
    nodes: [],
    more: false,
  });
  const ready = { ...base, phase: "ready" as const, done: 120 };
  const line = (l: Links) => statusLine(ready, repo(), l);
  assert.equal(line(links("resolving")).text, "Ready: 120 files, finding connections");
  assert.equal(line(links("updating")).text, "Ready: 120 files, updating connections");
  assert.equal(line(links("ready")).text, "Ready: 120 files, measuring connections");
  assert.equal(line(links("ready", true)).text, "Ready: 120 files");
  assert.equal(line(links("off")).text, "Ready: 120 files");
  // The city is ready: that is what is announced, not the connections' work.
  assert.equal(line(links("resolving")).kind, "ready");
  assert.equal(line(links("resolving")).announce, "Ready");
  assert.equal(statusLine({ ...ready, done: 0 }, repo(), links("updating")).text, "Ready");
});

test("the SCIP label says what the index gave, or why it is not used (#457)", () => {
  const scip = (s: Partial<ScipStatus>): Links => ({
    phase: "ready",
    measuresCurrent: true,
    generation: 1,
    nodes: [],
    more: false,
    scip: { phase: "used", file: "index.scip", documents: 0, used: 0, empty: 0, stale: 0, reason: null, replaced: 0, ...s },
  });
  assert.equal(scipLabel(undefined), null);
  assert.equal(scipLabel({ ...scip({}), scip: null }), null);
  assert.equal(scipLabel(scip({ phase: "reading" })), "SCIP: reading index.scip");
  assert.equal(scipLabel(scip({ phase: "importing" })), "SCIP: using index.scip");
  assert.equal(
    scipLabel(scip({ documents: 1200, used: 1180, stale: 20 })),
    "SCIP: 1,180 of 1,200 documents used, 20 skipped because the file changed after the index was made",
  );
  assert.equal(scipLabel(scip({ documents: 1, used: 1 })), "SCIP: 1 of 1 document used");
  assert.equal(
    scipLabel(scip({ documents: 3, used: 3, replaced: 1 })),
    "SCIP: 3 of 3 documents used; 1 file changed since, found by static analysis",
  );
  assert.equal(
    scipLabel(scip({ phase: "refused", reason: "the SCIP index is refused: another repository" })),
    "SCIP not used: the SCIP index is refused: another repository",
  );
  assert.match(scipLabel(scip({ phase: "dropped" })) ?? "", /next open/);
  // Documents that gave no connection are not called used (bug #565).
  assert.equal(
    scipLabel(scip({ documents: 3, used: 1, empty: 1, stale: 1 })),
    "SCIP: 1 of 3 documents used, 1 skipped because the file changed after the index was made, 1 read but gave no exact connection",
  );
});

test("ready says while the git history is read, after the connections' words (#443)", () => {
  const history = (phase: History["phase"], over: Partial<History> = {}): History => ({
    phase,
    commits: 0,
    blameDone: 0,
    blameTotal: 0,
    complete: true,
    oldestTime: null,
    generation: 0,
    ...over,
  });
  const ready = { ...base, phase: "ready" as const, done: 120 };
  const line = (h: History, l?: Links) => statusLine(ready, repo(), l, h).text;
  assert.equal(line(history("reading")), "Ready: 120 files, reading history");
  assert.equal(line(history("reading", { commits: 12345 })), "Ready: 120 files, reading history: 12,345 commits");
  assert.equal(line(history("blaming")), "Ready: 120 files, reading history: blame");
  assert.equal(
    line(history("blaming", { blameDone: 30, blameTotal: 9000 })),
    "Ready: 120 files, reading history: blame 30 of 9,000 files",
  );
  assert.equal(line(history("failed")), "Ready: 120 files, history could not be read");
  for (const done of ["off", "ready", "noGit"] as const) assert.equal(line(history(done)), "Ready: 120 files");
  const links: Links = { phase: "ready", measuresCurrent: false, generation: 1, nodes: [], more: false };
  assert.equal(
    line(history("reading", { commits: 3 }), links),
    "Ready: 120 files, measuring connections, reading history: 3 commits",
  );
  // The city is ready: that is what is announced.
  assert.equal(statusLine(ready, repo(), undefined, history("reading")).announce, "Ready");
});

test("a short history says so once it has been read, and only with git (#443)", () => {
  const h = (phase: History["phase"], complete: boolean): History => ({
    phase,
    commits: 5,
    blameDone: 0,
    blameTotal: 0,
    complete,
    oldestTime: 1_700_000_000,
    generation: 0,
  });
  const ids = (hist: History, git: RepoInfo["git"] = "shallow") =>
    activeNotices({ ...base, phase: "ready", done: 3 }, repo(git), false, hist);
  assert.deepEqual(ids(h("ready", false)), ["short-history"]);
  assert.deepEqual(ids(h("blaming", false)), [], "completeness is known when the run ends");
  assert.deepEqual(ids(h("reading", false)), [], "not known until the walk is done");
  assert.deepEqual(ids(h("ready", true)), []);
  assert.deepEqual(ids(h("noGit", false)), []);
  assert.equal(historyIsShort(undefined), false);
  assert.equal(historyDate(1_700_000_000), "2023-11-14");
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
