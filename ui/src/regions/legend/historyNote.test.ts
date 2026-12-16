// The legend's note for a Git lens (#558, SDD 17.3).

import { test } from "node:test";
import assert from "node:assert/strict";
import type { History, LensInfo } from "../../api/client.ts";
import { mockGitLenses, mockLenses } from "../../api/mock/fixture.ts";
import { historyDate, historyNote } from "./historyNote.ts";

const [churn, age, owners, risk] = mockGitLenses(true);
const size: LensInfo = mockLenses(null)[1];
const history = (over: Partial<History> = {}): History => ({
  phase: "ready",
  commits: 120,
  blameDone: 40,
  blameTotal: 40,
  complete: true,
  oldestTime: 1_600_000_000,
  generation: 3,
  ...over,
});

test("a lens that reads no history has no note", () => {
  assert.equal(historyNote(size, history({ phase: "noGit" }), "none"), null);
});

test("outside a Git repository every Git lens needs git history", () => {
  for (const lens of [churn, age, owners, risk]) {
    assert.match(historyNote(lens, history({ phase: "noGit" }), "none") ?? "", /^Needs git history/);
    assert.match(historyNote(lens, history(), "none") ?? "", /^Needs git history/);
  }
});

test("while the history is read the lenses say so; blame lenses wait for blame", () => {
  assert.match(historyNote(churn, history({ phase: "reading" }), "full") ?? "", /^Reading the git history/);
  assert.match(historyNote(churn, history({ phase: "off" }), "full") ?? "", /^Git history is not read yet/);
  const blaming = history({ phase: "blaming", blameDone: 1200, blameTotal: 3400 });
  assert.equal(historyNote(owners, blaming, "full"), "Reading who wrote each line: 1,200 of 3,400 files so far.");
  assert.equal(historyNote(risk, blaming, "full"), "Reading who wrote each line: 1,200 of 3,400 files so far.");
  // Churn and Age have their values once the commits are read.
  assert.equal(historyNote(churn, blaming, "full"), null);
  assert.equal(historyNote(age, blaming, "full"), null);
  assert.match(historyNote(age, history({ phase: "failed" }), "full") ?? "", /could not be read/);
});

test("a shallow clone says how far back the history goes", () => {
  const shallow = history({ complete: false, oldestTime: 1_600_000_000 });
  assert.equal(
    historyNote(churn, shallow, "shallow"),
    "History goes back to 2020-09-13 only (a shallow clone): older changes are not counted.",
  );
  assert.equal(historyNote(churn, history(), "full"), null);
  assert.equal(historyDate(0), "1970-01-01");
});

test("the window applies to Churn only; blame lenses say it does not", () => {
  assert.deepEqual(
    [churn, age, owners, risk].map((l) => l.history),
    ["window", "commits", "blame", "blame"],
  );
  for (const l of [owners, risk]) assert.match(l.note ?? "", /time window does not apply/);
});
