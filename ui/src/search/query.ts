// What a query in the search box asks for (SDD 10, Search). Pure, so Node
// can test it.
//
// - Empty: the landmarks and recent searches.
// - `route:`, `table:`, `env:` and `@`: arrive with a later milestone (M3 and
//   the owners stories); the box says so instead of returning nothing.
// - `text:`: full-text hits, shown by story 06; until then the box says so.
// - Anything else: names and paths, and the commands whose name matches.

export type QueryKind =
  | { kind: "empty" }
  | { kind: "names"; text: string }
  | { kind: "text"; text: string }
  | { kind: "later"; prefix: LaterPrefix };

/** Prefixes the SDD names that this milestone does not answer. */
export type LaterPrefix = "route:" | "table:" | "env:" | "@";

const LATER: readonly LaterPrefix[] = ["route:", "table:", "env:", "@"];

export function classify(raw: string): QueryKind {
  const q = raw.trim();
  if (q === "") return { kind: "empty" };
  const lower = q.toLowerCase();
  for (const prefix of LATER) {
    if (lower.startsWith(prefix)) return { kind: "later", prefix };
  }
  if (lower.startsWith("text:")) return { kind: "text", text: q.slice(5).trim() };
  return { kind: "names", text: q };
}

/**
 * Splits `text` into runs at the matched UTF-16 offsets, so a component can
 * mark them with elements (never HTML). Offsets out of range are ignored.
 */
export function matchRuns(text: string, matched: readonly number[]): { text: string; hit: boolean }[] {
  const at = new Set(matched.filter((i) => i >= 0 && i < text.length));
  const runs: { text: string; hit: boolean }[] = [];
  for (let i = 0; i < text.length; i++) {
    const hit = at.has(i);
    const last = runs[runs.length - 1];
    if (last && last.hit === hit) last.text += text[i];
    else runs.push({ text: text[i], hit });
  }
  return runs;
}
