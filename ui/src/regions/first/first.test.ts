import assert from "node:assert/strict";
import test from "node:test";
import type { IndexState, RepoInfo } from "../../api/bindings.ts";
import { firstMode, nextRow, noticeText } from "./first.ts";

const index = (phase: IndexState["phase"], done = 0): IndexState => ({
  phase,
  stage: null,
  done,
  total: null,
  parseProblems: 0,
  error: null,
});
const repo: RepoInfo = { name: "r", branch: null, rootLabel: "r", levels: [], git: "none" };

test("the full panel shows with no repository only", () => {
  assert.equal(firstMode(null, index("noRepo")), "full");
  assert.equal(firstMode(null, index("indexing")), null);
});

test("the compact panel shows over a ready repository with no files only", () => {
  assert.equal(firstMode(repo, index("ready", 0)), "compact");
  assert.equal(firstMode(repo, index("ready", 3)), null);
  assert.equal(firstMode(repo, index("indexing", 0)), null, "still indexing");
  assert.equal(firstMode(repo, index("updating", 0)), null);
  assert.equal(firstMode(repo, index("error", 0)), null);
});

test("every refusal has words", () => {
  for (const n of ["several", "notAFolder", "unreadable"] as const) {
    assert.ok(noticeText(n).length > 0);
  }
});

test("arrow keys move through the rows and wrap", () => {
  assert.equal(nextRow(0, 3, "ArrowDown"), 1);
  assert.equal(nextRow(2, 3, "ArrowDown"), 0);
  assert.equal(nextRow(0, 3, "ArrowUp"), 2);
  assert.equal(nextRow(1, 3, "Home"), 0);
  assert.equal(nextRow(1, 3, "End"), 2);
  assert.equal(nextRow(1, 3, "a"), 1);
  assert.equal(nextRow(0, 0, "ArrowDown"), -1);
});
