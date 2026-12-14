// Which connection rows an Overview section shows (#447, SDD 17.1). Plain
// functions over the rows of `getConnections`, so Node tests can load them.

import type { Confidence, EdgeKind } from "../../api/bindings.ts";
import type { LinkRow } from "../../api/frame.ts";

/** The most rows one section draws; the rest are behind "show all". */
export const MAX_EDGE_ROWS = 20;

const DEPENDENCY: readonly EdgeKind[] = ["imports", "calls", "usesType", "inherits"];
const RANK: readonly Confidence[] = ["possible", "likely", "resolved", "exact"];

export type EdgeSection = "imports" | "usedBy" | "callers" | "callees" | "out" | "in";

const WANTS: Record<EdgeSection, (r: LinkRow) => boolean> = {
  imports: (r) => r.direction === "out" && r.edgeKind === "imports",
  usedBy: (r) => r.direction === "in" && r.edgeKind != null && DEPENDENCY.includes(r.edgeKind),
  callers: (r) => r.direction === "in" && r.edgeKind === "calls",
  callees: (r) => r.direction === "out" && r.edgeKind === "calls",
  out: (r) => r.direction === "out" && r.edgeKind != null && DEPENDENCY.includes(r.edgeKind),
  in: (r) => r.direction === "in" && r.edgeKind != null && DEPENDENCY.includes(r.edgeKind),
};

/** The rows of `section`, the surest and most referenced first, then by path. */
export function sectionRows(rows: readonly LinkRow[], section: EdgeSection): LinkRow[] {
  return rows
    .filter(WANTS[section])
    .sort(
      (a, b) =>
        RANK.indexOf(b.confidence ?? "possible") - RANK.indexOf(a.confidence ?? "possible") ||
        b.count - a.count ||
        (a.path || a.name).localeCompare(b.path || b.name) ||
        a.id.localeCompare(b.id),
    );
}
