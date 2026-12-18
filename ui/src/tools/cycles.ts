// What the Cycles and Unused tools (#509) make of an answer. Pure functions,
// so the Node test runner can load them (type stripping only: no enums).

import type { ExportTable, NodeId } from "../api/bindings.ts";
import type { LinkRow, LinksFrame } from "../api/frame.ts";

/** Rows a list shows before "Show all" (as the other lists). */
export const LIST_ROWS = 20;

export interface Cycle {
  /** The cycle number Rust gave it (largest first). */
  group: number;
  /** A key that stays the same while the members do. */
  key: string;
  size: number;
  /** Members in the order of the drawn loop, then those off it by path. */
  members: LinkRow[];
}

/** The cycles of a `cycles` frame, largest first; empty for another query. */
export function cyclesOf(frame: LinksFrame): Cycle[] {
  const s = frame.meta.summary;
  if (s.query !== "cycles") return [];
  const byGroup = new Map<number, LinkRow[]>();
  for (const r of frame.rows) {
    const list = byGroup.get(r.group);
    if (list) list.push(r);
    else byGroup.set(r.group, [r]);
  }
  const out: Cycle[] = [];
  for (const [group, rows] of byGroup) {
    const members = [...rows].sort((a, b) => {
      // Rows on the loop first by place; 0 is off the loop.
      const pa = a.count === 0 ? Infinity : a.count;
      const pb = b.count === 0 ? Infinity : b.count;
      return pa - pb || a.path.localeCompare(b.path);
    });
    out.push({
      group,
      key: rows.map((r) => r.id).sort().join(","),
      size: s.sizes[group] ?? rows.length,
      members,
    });
  }
  // Rust sends largest first; keep that, ties by group number.
  return out.sort((a, b) => b.size - a.size || a.group - b.group);
}

/** What a chosen cycle lights: every member the answer holds, at full strength. */
export function cycleLight(cycle: Cycle): { nodes: NodeId[]; tiers: number[] } {
  return { nodes: cycle.members.map((m) => m.id), tiers: cycle.members.map(() => 0) };
}

/** The member to fly to: the first on the loop. */
export function cycleStart(cycle: Cycle): NodeId | null {
  const first = cycle.members[0];
  return first && first.count > 0 ? first.id : null;
}

export function ringsTable(cycles: Cycle[]): ExportTable {
  return {
    name: "cycles",
    columns: ["ring", "size", "kind", "firstPath", "listedMembers"],
    rows: cycles.map(({ group, size, members }) =>
      [group + 1, size, members[0].kind, members[0].path, members.length]),
  };
}

export function membersTable({ group, members }: Cycle): ExportTable {
  return {
    name: "cycle-members",
    columns: ["ring", "kind", "name", "path", "loopPosition"],
    rows: members.map((m) => [group + 1, m.kind, m.name, m.path, m.count || ""]),
  };
}

export function unusedTable(name: string, rows: LinkRow[]): ExportTable {
  return {
    name,
    columns: ["level", "kind", "name", "path", "line", "lines"],
    rows: rows.map((r) => [r.level ?? "", r.kind, r.name, r.path, r.line || "", r.kind === "file" ? r.count : ""]),
  };
}

export interface UnusedLists {
  files: LinkRow[];
  symbols: LinkRow[];
  possibly: LinkRow[];
  counts: { files: number; symbols: number; possibly: number };
  note: string;
}

/** The unused lists of an `unused` frame: sure files, sure symbols, and the possibly unused group. */
export function unusedOf(frame: LinksFrame): UnusedLists | null {
  const s = frame.meta.summary;
  if (s.query !== "unused") return null;
  const files: LinkRow[] = [];
  const symbols: LinkRow[] = [];
  const possibly: LinkRow[] = [];
  for (const r of frame.rows) {
    if (r.level === "possiblyUnused") possibly.push(r);
    else if (r.kind === "symbol") symbols.push(r);
    else files.push(r);
  }
  return {
    files,
    symbols,
    possibly,
    counts: { files: s.files, symbols: s.symbols, possibly: s.possiblyUnusedFiles + s.possiblyUnusedSymbols },
    note: s.note,
  };
}
