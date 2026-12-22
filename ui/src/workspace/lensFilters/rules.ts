import type { LensId } from "../../api/client.ts";
import type { FilterFact } from "../filterFacts.ts";

import { comparisons, measures, type Measure, type Comparison } from "../../strings/lensFilters.ts";
export { comparisons, measures, describe, type Measure, type Comparison } from "../../strings/lensFilters.ts";

export type Rule = { measure: Measure; op: Comparison; value: string; not: boolean };
export type Group = { match: "all" | "any"; not: boolean; rules: Clause[] };
export type Clause = Rule | Group;
export type Facts = Map<LensId, Map<string, FilterFact>>;
type File = { id: string; path: string };
type Truth = boolean | null;

export const MAX_DEPTH = 3;
export const MAX_CLAUSES = 32;
export const MAX_TEXT = 256;
export const empty = (): Group => ({ match: "all", not: false, rules: [] });
export function newRule(measure: Measure = "size"): Rule {
  const choices = measures[measure].choices;
  if (choices) return { measure, not: false, op: "eq", value: choices[0] };
  if (measure === "path") return { measure, not: false, op: "contains", value: "" };
  return { measure, not: false, op: "gte", value: measure === "size" ? "100" : "1" };
}

export function validValue({ measure, value }: Rule) {
  if (!value.trim() || value.length > MAX_TEXT) return false;
  const { choices } = measures[measure];
  if (choices) return choices.includes(value);
  if (measure === "path") return true;
  return /^-?(?:\d+\.?\d*|\.\d+)$/.test(value) &&
    Number.isFinite(measure === "custom" ? Math.fround(Number(value)) : Number(value));
}

// Also enforce bounds on saved expressions. A malformed or half-written rule
// must never be dropped silently, especially inside an exclusion.
export function validTree(raw: unknown): raw is Group {
  let remaining = MAX_CLAUSES;
  function check(c: unknown, depth: number): boolean {
    if (--remaining < 0 || !c || typeof c !== "object" || !("not" in c) || typeof c.not !== "boolean") return false;
    if ("rules" in c) {
      return depth <= MAX_DEPTH && "match" in c && (c.match === "all" || c.match === "any") &&
        Array.isArray(c.rules) && c.rules.length > 0 && c.rules.every(r => check(r, depth + 1));
    }
    const rule = c as Rule;
    return depth > 0 && typeof rule.measure === "string" && Object.hasOwn(measures, rule.measure) &&
      typeof rule.op === "string" && Object.hasOwn(comparisons(rule.measure), rule.op) &&
      typeof rule.value === "string" && validValue(rule);
  }
  return check(raw, 0);
}

export function reading(rule: Rule, file: File, facts: Facts) {
  const { lens, choices } = measures[rule.measure];
  if (!lens) return file.path;
  const row = facts.get(lens)?.get(file.id);
  return (choices ? row?.category : row?.value) ?? null;
}

function compare(rule: Rule, file: File, facts: Facts): Truth {
  const actual = reading(rule, file, facts);
  if (actual === null) return null;
  const target = rule.value;
  // Custom heights travel in f32 frames. Round the entered threshold to
  // that same precision before comparing decimal values such as 0.1.
  const threshold = rule.measure === "custom" ? Math.fround(Number(target)) : Number(target);
  switch (rule.op) {
    case "gte": return Number(actual) >= threshold;
    case "lte": return Number(actual) <= threshold;
    case "gt": return Number(actual) > threshold;
    case "lt": return Number(actual) < threshold;
    case "eq": return actual === (typeof actual === "number" ? threshold : target);
    case "contains": return String(actual).includes(target);
    case "starts": return String(actual).startsWith(target);
    case "ends": return String(actual).endsWith(target);
  }
}

// A single false decides AND. A single true decides OR. Otherwise a
// missing measurement makes the result unknown, even if negated.
export function evaluate(c: Clause, file: File, facts: Facts): Truth {
  let result: Truth;
  if ("rules" in c) {
    const all = c.match === "all";
    result = all;
    for (const child of c.rules) {
      const match = evaluate(child, file, facts);
      if (match === !all) {
        result = match;
        break;
      }
      if (match === null) result = null;
    }
  } else {
    result = compare(c, file, facts);
  }
  return result === null || !c.not ? result : !result;
}

export function inspectTree(group: Group) {
  const lenses = new Set<LensId>();
  let count = 0;
  function visit(c: Clause) {
    count++;
    if ("rules" in c) c.rules.forEach(visit);
    else {
      const lens = measures[c.measure].lens;
      if (lens) lenses.add(lens);
    }
  }
  visit(group);
  return { count, sources: [...lenses].sort() };
}
