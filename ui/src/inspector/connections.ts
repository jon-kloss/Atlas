// What the Connections tab shows, as plain data (#448): the rows of one
// `getConnections` answer grouped by direction, then kind, each group's rows
// ordered by references and then path (open point: the SDD gives no order;
// the default of the plan), flattened into items a windowed list can draw.
// Kept free of enums and parameter properties so Node's test runner can load it.

import type { Confidence, Direction, EdgeKind } from "../api/bindings.ts";
import type { LinkRow } from "../api/frame.ts";

const KINDS: readonly EdgeKind[] = [
  "imports",
  "calls",
  "usesType",
  "inherits",
  "reads",
  "writes",
  "sends",
  "receives",
  "loads",
  "configuredBy",
  "tests",
  "generates",
  "changesWith",
];

export type ConnectionItem =
  | { type: "direction"; key: string; direction: Direction; files: number }
  | { type: "together"; key: string; files: number }
  | { type: "group"; key: string; direction: Direction | null; kind: EdgeKind; files: number; references: number }
  | { type: "row"; key: string; direction: Direction | null; row: LinkRow };

export interface Built {
  items: ConnectionItem[];
  /** Rows kept after the filter. */
  shown: number;
  /** Possible rows left out by the filter. */
  hiddenPossible: number;
}

/** The kinds with a direction; changing together has none (#506). */
const DIRECTED: readonly EdgeKind[] = KINDS.filter((k) => k !== "changesWith");

const RANK: readonly Confidence[] = ["possible", "likely", "resolved", "exact"];

const byPath = (a: LinkRow, b: LinkRow) => (a.path || a.name).localeCompare(b.path || b.name);

/** Groups `rows`; Possible rows only when `includePossible`. Never changes `rows`. */
export function buildItems(rows: readonly LinkRow[], includePossible: boolean): Built {
  let hiddenPossible = 0;
  const hiddenTogether = new Set<string>();
  const buckets = new Map<string, LinkRow[]>();
  for (const r of rows) {
    if (r.direction == null || r.edgeKind == null || r.confidence == null) continue;
    if (r.confidence === "possible" && !includePossible) {
      // Changing together arrives once per direction: count the file once.
      if (r.edgeKind !== "changesWith" || !hiddenTogether.has(r.id)) hiddenPossible += 1;
      if (r.edgeKind === "changesWith") hiddenTogether.add(r.id);
      continue;
    }
    // Changing together has no direction: both ends are one bucket, one row per file (#506).
    const k = r.edgeKind === "changesWith" ? "together" : `${r.direction}/${r.edgeKind}`;
    const b = buckets.get(k);
    if (b) b.push(r);
    else buckets.set(k, [r]);
  }
  const items: ConnectionItem[] = [];
  let shown = 0;
  for (const direction of ["out", "in"] as const) {
    const groups = DIRECTED.map((kind) => ({ kind, rows: buckets.get(`${direction}/${kind}`) })).filter(
      (g): g is { kind: EdgeKind; rows: LinkRow[] } => g.rows != null,
    );
    if (groups.length === 0) continue;
    // Distinct files: one file can be in several groups (#506).
    const files = new Set(groups.flatMap((g) => g.rows.map((r) => r.id))).size;
    items.push({ type: "direction", key: direction, direction, files });
    for (const g of groups) {
      g.rows.sort((a, b) => b.count - a.count || byPath(a, b));
      items.push({
        type: "group",
        key: `${direction}/${g.kind}`,
        direction,
        kind: g.kind,
        files: g.rows.length,
        references: g.rows.reduce((n, r) => n + r.count, 0),
      });
      for (const row of g.rows) {
        items.push({ type: "row", key: `${direction}/${g.kind}/${row.id}/${row.confidence}/${items.length}`, direction, row });
      }
      shown += g.rows.length;
    }
  }
  const together = buckets.get("together");
  if (together) {
    const rows = [...together.reduce((m, r) => {
      const old = m.get(r.id);
      if (!old || RANK.indexOf(r.confidence!) > RANK.indexOf(old.confidence!) || (r.confidence === old.confidence && r.count > old.count)) m.set(r.id, r);
      return m;
    }, new Map<string, LinkRow>()).values()].sort((a, b) => b.count - a.count || byPath(a, b));
    items.push({ type: "together", key: "together", files: rows.length });
    items.push({
      type: "group",
      key: "together/changesWith",
      direction: null,
      kind: "changesWith",
      files: rows.length,
      references: rows.reduce((n, r) => n + r.count, 0),
    });
    for (const row of rows) items.push({ type: "row", key: `together/${row.id}/${row.confidence}/${items.length}`, direction: null, row });
    shown += rows.length;
  }
  return { items, shown, hiddenPossible };
}

export type { Confidence };
