import type { LensId } from "../../api/client.ts";
import type { FilterFact } from "../filterFacts.ts";

const numbers = { gte: "at least", lte: "at most", eq: "equal to", gt: "over", lt: "under" };
const paths = { contains: "contains", starts: "starts with", ends: "ends with", eq: "is" };
const categories = { eq: "is" };

export type Comparison = keyof typeof numbers | keyof typeof paths;
interface MeasureInfo {
  lens?: LensId;
  label: string;
  choices?: readonly string[];
}
export type Measure = LensId | "path" | "cycleMember" | "unusedStatus" | "visibility";
export const measures: Record<Measure, MeasureInfo> = {
  size: { lens: "size", label: "Size · lines" },
  path: { label: "File path" },
  language: { lens: "language", label: "Language", choices: [
    "Rust", "TypeScript", "JavaScript", "Python", "Go", "C", "C++", "C#", "Java", "Other",
  ] },
  complexity: { lens: "complexity", label: "Max function complexity" },
  churn: { lens: "churn", label: "Churn · lines changed" },
  dependencies: { lens: "dependencies", label: "Dependencies · fan-in" },
  cycleMember: { lens: "cycles", label: "Cycle status", choices: ["In a cycle", "Not in a cycle"] },
  cycles: { lens: "cycles", label: "Cycle size · files" },
  structure: { lens: "structure", label: "Reach · dependent files" },
  age: { lens: "age", label: "Age · days since added" },
  owners: { lens: "owners", label: "Owners · authors" },
  knowledgeRisk: { lens: "knowledgeRisk", label: "Lines by one person" },
  visibility: { lens: "publicApi", label: "Public API", choices: ["Exports symbols", "Internal"] },
  publicApi: { lens: "publicApi", label: "Exported symbols" },
  unusedStatus: { lens: "unused", label: "Usage", choices: ["Unused", "Possibly unused", "In use"] },
  unused: { lens: "unused", label: "Removable lines" },
  custom: { lens: "custom", label: "Custom · height value" },
};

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

export function comparisons(field: Measure): Partial<Record<Comparison, string>> {
  if (field === "path") return paths;
  return measures[field].choices ? categories : numbers;
}

export function validValue({ measure, value }: Rule) {
  if (!value.trim() || value.length > MAX_TEXT) return false;
  const { choices } = measures[measure];
  if (choices) return choices.includes(value);
  if (measure === "path") return true;
  return /^-?(?:\d+\.?\d*|\.\d+)$/.test(value) && Number.isFinite(Number(value));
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

function sentence(c: Rule, windowLabel: string) {
  const op = comparisons(c.measure)[c.op];
  const amount = (c.op === "eq" ? "exactly" : op) + " " + c.value;
  const n = (unit: string) => amount + " " + unit + (Number(c.value) === 1 ? "" : "s");
  switch (c.measure) {
    case "path": return "path " + op + " " + JSON.stringify(c.value);
    case "language": return "language is " + c.value;
    case "size": return n("line");
    case "cycleMember": return c.value.toLowerCase();
    case "cycles": return "cycle size is " + n("file");
    case "unusedStatus": return c.value.toLowerCase();
    case "unused": return n("removable line");
    case "structure": return "reachable from " + n("file");
    case "dependencies": return "used directly by " + n("file");
    case "complexity": return "highest function complexity is " + amount;
    case "churn": return n("line") + " changed (" + windowLabel.toLowerCase() + ")";
    case "age": return "added " + n("day") + " ago";
    case "knowledgeRisk": return n("line") + " by one person";
    case "owners": return n("author");
    case "publicApi": return n("exported symbol");
    case "visibility": return c.value.toLowerCase();
    case "custom": return "custom height is " + amount;
  }
}

export function describe(c: Clause, windowLabel = "current time window"): string {
  function clause(item: Clause, nested: boolean): string {
    if (!("rules" in item)) {
      const text = sentence(item, windowLabel);
      return item.not ? "NOT (" + text + ")" : text;
    }
    const text = item.rules.map(child => clause(child, true)).join(item.match === "all" ? " AND " : " OR ");
    if (item.not) return "NOT (" + text + ")";
    return nested && item.rules.length > 1 ? "(" + text + ")" : text;
  }
  const text = clause(c, false);
  return text.charAt(0).toUpperCase() + text.slice(1);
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
  switch (rule.op) {
    case "gte": return Number(actual) >= Number(target);
    case "lte": return Number(actual) <= Number(target);
    case "gt": return Number(actual) > Number(target);
    case "lt": return Number(actual) < Number(target);
    case "eq": return actual === (typeof actual === "number" ? Number(target) : target);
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
