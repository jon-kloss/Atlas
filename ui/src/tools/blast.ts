// What the Blast radius tool (#449) makes of an answer: the files to light
// with a strength tier each, and the rows to list. Pure functions, so the
// Node test runner can load them (type stripping only: no enums).

import type { ExportTable, NodeId, NodeRef } from "../api/bindings.ts";
import type { LinkRow, LinksFrame } from "../api/frame.ts";

/** The depth the tool starts at (SDD 6.5). */
export const DEFAULT_DEPTH = 2;
/** The deepest the depth control goes (#449 plan: 1 to 5). */
export const MAX_DEPTH = 5;
/** The most file rows the panel lists; the counts above always cover all. */
export const MAX_LISTED = 200;

/** Nodes to light and a tier each (0 brightest), for `setHighlight`. */
export interface BlastLight {
  nodes: NodeId[];
  tiers: number[];
}

/**
 * The lit set of an answer: every dependant at its layer less one, so
 * direct dependants are brightest; the selection itself at tier 0 when it is
 * a file (Rust's map holds no symbols, and a folder stands for all its
 * files, which would light everything it contains). Nothing when nothing
 * depends on it: dimming the city to light one file would say nothing.
 */
export function blastLight(selection: NodeRef, rows: readonly LinkRow[]): BlastLight {
  const nodes: NodeId[] = [];
  const tiers: number[] = [];
  if (rows.length === 0) return { nodes, tiers };
  if (selection.kind === "file") {
    nodes.push(selection.id);
    tiers.push(0);
  }
  for (const r of rows) {
    nodes.push(r.id);
    tiers.push(Math.max(0, r.depth - 1));
  }
  return { nodes, tiers };
}

/** The listed rows by layer, in answer order (by layer, then path), cut at `max`. */
export function rowsByDepth(rows: readonly LinkRow[], max = MAX_LISTED): { depth: number; rows: LinkRow[] }[] {
  const out: { depth: number; rows: LinkRow[] }[] = [];
  for (const r of rows.slice(0, max)) {
    const last = out[out.length - 1];
    if (last && last.depth === r.depth) last.rows.push(r);
    else out.push({ depth: r.depth, rows: [r] });
  }
  return out;
}

/** The blast radius parts of a frame's summary, or null for another query. */
export function blastSummary(frame: LinksFrame) {
  const s = frame.meta.summary;
  return s.query === "blastRadius" ? s : null;
}

/**
 * The answer as an export table (#475): one row per file, nearest layer
 * first, with its layer, name and repository-relative path. Only the rows
 * the frame holds; `meta.total` may be larger.
 */
export function blastTable(rows: readonly LinkRow[]): ExportTable {
  return {
    name: "blast-radius",
    columns: ["depth", "name", "path"],
    rows: [...rows]
      .sort((a, b) => a.depth - b.depth || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0))
      .map((r) => [r.depth, r.name, r.path]),
  };
}
