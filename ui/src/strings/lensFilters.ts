// Three.js map rule editor, summaries and accessible controls (#772).
import type { LensId } from "../api/client.ts";
import type { Rule, Clause } from "../workspace/lensFilters/rules.ts";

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

export function comparisons(field: Measure): Partial<Record<Comparison, string>> {
  if (field === "path") return paths;
  return measures[field].choices ? categories : numbers;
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

export const filterStrings = {
  view: "View lens", filters: "Filters",
  exclude: "Exclude", excludeGroup: "Exclude group", excludeRule: "Exclude rule",
  rule: "Rule", measure: "Measure", value: "Value", comparison: "Comparison",
  removeRule: "Remove rule", removeGroup: "Remove group",
  pathExample: "e.g. tests/", number: "Number",
  pathHint: "Enter a case-sensitive path or fragment.", numberHint: "Enter a number.",
  missing: "No data for this file",
  evidence: (passes: boolean, value: number | string | null) => (passes ? "Pass" : "Fail") + " · " + value,
  group: "Rule group", match: "Match rules", all: "Match all (AND)", any: "Match any (OR)",
  nestedHint: "Add a rule or remove this group.",
  hint: "Choose a measure from any lens. Exclude reverses a rule or a whole group (NOT).",
  addRule: "Add rule", addGroup: "Add group", full: "Remove a rule or group to add another.",
  incomplete: "Complete every rule to filter the map.", checking: "Checking files…",
  count: (matches: number, mapped: number) => matches === 0 ? "No matching files" :
    matches.toLocaleString() + " of " + mapped.toLocaleString() + " mapped files",
  clear: "Clear filter", churn: "Churn follows the current map time window.",
  partial: "Only available Git history is included.",
  scope: (mapped: number, total: number) =>
    "Only " + mapped.toLocaleString() + " of " + total.toLocaleString() + " repository files are mapped.",
  loadFailed: (names: string[]) => "Could not load " + names.join(", ") + ".",
  retry: "Retry",
  unknown: (n: number) => "Insufficient data for " + n.toLocaleString() + (n === 1 ? " file." : " files.") +
    " Missing values stay unknown even when excluded.",
  selected: (matches: boolean, path: string) => (matches ? "Matches" : "Outside filter") + " · " + path,
  readFailed: "Local filters could not be read. You can still filter the map.",
  resetQuestion: "Remove all saved filters for this repository?",
  removeAll: "Remove all", cancel: "Cancel", reset: "Reset saved filters",
  name: "Filter name", nameExample: "e.g. Busy services",
  update: "Update filter", saveNew: "Save as new", save: "Save filter",
  local: "Saved on this device for this repository.",
  deleteQuestion: (name: string) => "Delete “" + name + "” from saved filters?",
  delete: "Delete", deleteSaved: "Delete saved filter", saved: "Saved filters",
  writeFailed: "Could not write to local storage. Your edits are still here.",
  duplicate: "That name is taken. Choose another or open the saved filter to update it.",
  conflict: "Saved filters changed in another window. Reopen the latest filter or save your edits under a new name.",
  savedHere: "Saved on this device.", deleted: "Saved filter deleted.", resetDone: "Local filters reset.",
};
