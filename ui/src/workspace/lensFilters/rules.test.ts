import assert from "node:assert/strict";
import test from "node:test";
import {
  describe, empty, evaluate, inspectTree, newRule, validTree, MAX_CLAUSES, MAX_DEPTH,
  type Facts, type Group,
} from "./rules.ts";
import { keyFor, readSaved, writeSaved } from "./saved.ts";

const file = { id: "1", path: "src/main.ts" };
const demo: Group = {
  ...empty(),
  rules: [
    newRule(),
    {
      match: "any", not: false,
      rules: [newRule("cycleMember"), { ...newRule("dependencies"), value: "3" }],
    },
    { ...newRule("path"), value: "tests/", not: true },
  ],
};

test("AND, nested OR and NOT explain the exact decision in raw units", () => {
  assert.equal(validTree(demo), true);
  assert.equal(describe(demo),
    'At least 100 lines AND (in a cycle OR used directly by at least 3 files) AND NOT (path contains "tests/")');
  assert.deepEqual(inspectTree(demo), { count: 6, sources: ["cycles", "dependencies", "size"] });
  const facts: Facts = new Map();
  facts.set("size", new Map([["1", { value: 100, category: null }]]));
  assert.equal(evaluate(demo, file, facts), null);
  facts.set("cycles", new Map([["1", { value: 0, category: "Not in a cycle" }]]));
  assert.equal(evaluate(demo, file, facts), null);
  facts.set("dependencies", new Map([["1", { value: 3, category: null }]]));
  assert.equal(evaluate(demo, file, facts), true);
  assert.equal(evaluate({ ...demo, not: true }, file, facts), false);
  assert.equal(evaluate(demo, { ...file, path: "tests/main.ts" }, facts), false);
  facts.get("dependencies")!.get("1")!.value = 2;
  assert.equal(evaluate(demo, file, facts), false);
  facts.get("cycles")!.get("1")!.category = "In a cycle";
  assert.equal(evaluate(demo, file, facts), true);
  facts.get("size")!.get("1")!.value = 99;
  assert.equal(evaluate(demo, file, facts), false);
});

test("unknown evidence stays unknown under NOT except for a decisive sibling", () => {
  const exclude = { ...newRule("language"), not: true };
  const path = { ...newRule("path"), op: "starts" as const, value: "src/" };
  const facts: Facts = new Map();
  assert.equal(evaluate(exclude, file, facts), null);
  const group: Group = { match: "any", not: true, rules: [exclude, path] };
  assert.equal(evaluate(group, file, facts), false);
  assert.equal(evaluate({ ...group, match: "all" }, file, facts), null);
  assert.equal(evaluate({ ...group, match: "all" }, { ...file, path: "other.ts" }, facts), true);
  assert.equal(describe(newRule("churn"), "Last 30 days"), "At least 1 line changed (last 30 days)");
});

test("compare custom decimal thresholds in the same precision as the native metric", () => {
  const facts: Facts = new Map();
  facts.set("custom", new Map([[file.id, { category: null, value: Math.fround(0.1) }]]));
  for (const op of ["eq", "gte", "lte", "lt", "gt"] as const) {
    const rule = { ...newRule("custom"), op, value: "0.1" };
    assert.equal(evaluate(rule, file, facts), op !== "lt" && op !== "gt");
  }
});

test("validate stored types, quantities, operators, depth and count before use", () => {
  const size = newRule();
  for (const invalid of [
    empty(), newRule("path"), { ...size, value: "Infinity" }, { ...size, value: "1x" },
    { ...size, measure: "__proto__" }, { ...size, op: "contains" }, { ...size, op: "toString" },
    { ...newRule("language"), value: "invented" }, { ...size, value: null }, { ...size, not: 1 },
  ]) assert.equal(validTree({ ...empty(), rules: [invalid] }), false);
  let nested = { ...empty(), rules: [size] } as Group;
  for (let i = 0; i < MAX_DEPTH; i++) nested = { ...empty(), rules: [nested] };
  assert.ok(validTree(nested));
  assert.ok(!validTree({ ...empty(), rules: [nested] }));
  assert.ok(!validTree({ ...empty(), rules: Array(MAX_CLAUSES).fill(size) }));
});

test("save rules per repository and surface corrupt or unwritable storage", () => {
  const data = new Map<string, string>();
  const store = {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => data.set(k, v),
  };
  const key = keyFor("project", "root-a");
  const saved = [{ name: "Review", group: demo }];
  assert.equal(writeSaved(store, key, saved), true);
  assert.deepEqual(readSaved(store, key), saved);
  assert.deepEqual(readSaved(store, keyFor("project", "root-b")), []);
  for (const raw of ["{", "[{}]", "null", JSON.stringify([...saved, ...saved])]) {
    data.set(key, raw);
    assert.equal(readSaved(store, key), null);
    assert.equal(data.get(key), raw);
  }
  assert.equal(writeSaved({ ...store, setItem: () => { throw Error("quota"); } }, key, saved), false);
});
