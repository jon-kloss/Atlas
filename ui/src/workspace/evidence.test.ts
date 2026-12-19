import assert from "node:assert/strict";
import { test } from "node:test";
import { extractReferences } from "./evidence.ts";
import { layoutCity } from "./geometry.ts";
import { parseQuestion } from "./questions.ts";

const city = layoutCity(["main.ts", "src/main.ts", "src/check args.ts"].map((path, id) =>
  ({ path, id: String(id), value: 1 })));

test("diff headers resolve only complete repository paths after Git prefixes", () => {
  const diff = [
    "diff --git a/new/src/main.ts b/new/src/main.ts",
    "--- a/removed/main.ts",
    "+++ b/new/src/main.ts",
    "+++ /other/main.ts",
    "--- /dev/null",
    "+++ b/src/check args.ts",
    "--- a/src/check args.ts",
    "+++ src/main.ts\t2026-01-01",
  ];
  assert.deepEqual(extractReferences(city, diff.join("\n"), true, "/repo").map((r) => r.path),
    ["src/check args.ts", "src/main.ts"]);
});

test("a real folder named a or b in a plain unified diff is not a Git prefix", () => {
  for (const name of ["a/main.ts", "b/main.ts"]) {
    const paths = layoutCity([name, "main.ts"].map((path, id) => ({ path, id: String(id), value: 1 })));
    const diff = "--- " + name + "\n+++ " + name;
    assert.deepEqual(extractReferences(paths, diff, true, "/repo").map((r) => r.path), [name]);
  }
});

test("Git additions and deletions keep real a/ and b/ directories with and without prefixes", () => {
  const paths = layoutCity(["foo.rs", "b/foo.rs", "a/foo.rs"].map((path, id) => ({ path, id: String(id), value: 1 })));
  for (const prefix of [true, false]) {
    const a = prefix ? "a/" : "", b = prefix ? "b/" : "";
    const diff = [
      `diff --git ${a}b/foo.rs ${b}b/foo.rs`,
      "new file mode 100644", "--- /dev/null", "+++ " + b + "b/foo.rs",
      `diff --git ${a}a/foo.rs ${b}a/foo.rs`,
      "deleted file mode 100644", "--- " + a + "a/foo.rs", "+++ /dev/null",
    ];
    assert.deepEqual(extractReferences(paths, diff.join("\n"), true, "/repo").map((r) => r.path),
      ["b/foo.rs", "a/foo.rs"]);
  }
});

test("diff content that resembles headers is ignored until the next file", () => {
  const diff = [
    "--- a/src/main.ts",
    "+++ b/src/main.ts",
    "@@ -1,2 +1,2 @@ heading",
    " context",
    "--- a/main.ts",
    "+++ b/main.ts",
    "\\ No newline at end of file",
    "@@ -5,0 +6 @@",
    "+++ b/main.ts",
    "--- /dev/null",
    "+++ b/src/check args.ts",
  ];
  assert.deepEqual(extractReferences(city, diff.join("\r\n"), true, "/repo").map((r) => r.path),
    ["src/main.ts", "src/check args.ts"]);
});

test("frames in one file retain distinct cited lines and reject unrelated suffixes", () => {
  const stack = [
    "at run (src/main.ts:7:3)",
    "at /repo/src/main.ts:9:8",
    "at ./src/main.ts:7:12",
    "at fn (/repo/src/check args.ts:4)",
    "/other/src/main.ts:1",
    "/repo-other/main.ts:1",
    "unmatched/main.ts:1",
    "../main.ts:1",
    "main.ts:0",
  ];
  assert.deepEqual(extractReferences(city, stack.join("\r\n"), false, "/repo/"), [
    { id: "1", path: "src/main.ts", line: 7 },
    { id: "1", path: "src/main.ts", line: 9 },
    { id: "2", path: "src/check args.ts", line: 4 },
  ]);
});

test("absolute Windows frames must be inside the open repository", () => {
  const stack = "at run (D:\\repo\\src\\main.ts:4:1)\nD:\\elsewhere\\main.ts:2";
  assert.deepEqual(extractReferences(city, stack, false, "D:\\repo"), [
    { id: "1", path: "src/main.ts", line: 4 },
  ]);
  assert.deepEqual(extractReferences(city, stack, false, "repo"), []);
});

test("typed questions have deterministic actions independently of button labels", () => {
  assert.deepEqual(parseQuestion("  TRACE A STACK  "), { action: "stack" });
  assert.deepEqual(parseQuestion("What depends on this?"), { action: "dependants" });
  assert.deepEqual(parseQuestion("What if this fails?"), { action: "impact" });
  assert.deepEqual(parseQuestion("Find src/main.ts"), { action: "search", term: "src/main.ts" });
  const term = "crates/atlas-index/src/history.rs";
  assert.deepEqual(parseQuestion(`Show me ${term}`), { action: "search", term });
  assert.deepEqual(parseQuestion(term), { action: "search", term });
  assert.deepEqual(parseQuestion("show me around"), { action: "tour" });
  assert.deepEqual(parseQuestion("show me imports"), { action: "imports" });
  assert.deepEqual(parseQuestion("What are the imports of src/main.ts?"), { action: "imports", target: "src/main.ts" });
  assert.equal(parseQuestion("List missing.rs imports please").action, "search");
});
