// What the Path between tool (#510) makes of an answer: the paths as chains
// of rows, and the files to light for one. Pure functions, so the Node test
// runner can load them (type stripping only: no enums).

import type { Confidence, ExportTable, NodeId } from "../api/bindings.ts";
import type { LinkRow, LinksFrame } from "../api/frame.ts";

/** The most paths the tool asks for (open question Q15's default). */
export const MAX_PATHS = 20;

/** One path: its files in order, the start first. */
export interface PathChain {
  steps: LinkRow[];
}

/** Both Flows and Path between have the steps in dependency order.
 * The first row's confidence describes the whole path, not an incoming edge. */
type PathStep = Pick<LinkRow, "path"> & Partial<Pick<LinkRow, "kind" | "name" | "line" | "confidence">>;

export function pathTable(steps: readonly PathStep[]): ExportTable {
  return {
    name: "path",
    columns: ["step", "kind", "name", "path", "line", "incomingConfidence"],
    rows: steps.map((s, i) => [
      i + 1, s.kind ?? "file", s.name ?? s.path.split("/").at(-1) ?? "", s.path, s.line || "",
      i === 0 ? "" : s.confidence ?? "",
    ]),
  };
}

/** The path parts of a frame's summary, or null for another query. */
export function pathSummary(frame: LinksFrame) {
  const s = frame.meta.summary;
  return s.query === "paths" ? s : null;
}

/** The rows grouped by path number, each path's rows ordered by step. */
export function chains(rows: readonly LinkRow[]): PathChain[] {
  const by = new Map<number, LinkRow[]>();
  for (const r of rows) {
    const g = by.get(r.group);
    if (g) g.push(r);
    else by.set(r.group, [r]);
  }
  return [...by.keys()]
    .sort((a, b) => a - b)
    .map((k) => ({ steps: by.get(k)!.slice().sort((a, b) => a.count - b.count) }));
}

/** Nodes to light for a path and a tier each (all the brightest), for `setHighlight`. */
export function pathLight(chain: PathChain): { nodes: NodeId[]; tiers: number[] } {
  return { nodes: chain.steps.map((s) => s.id), tiers: chain.steps.map(() => 0) };
}

/**
 * A path's weakest link: Rust puts it on the path's first row (the other
 * rows carry the confidence of the edge from the step before). Null when the
 * row has none.
 */
export function weakestLink(chain: PathChain): Confidence | null {
  return chain.steps[0]?.confidence ?? null;
}

/** The confidence of the edge into step `i` (null for the start, which has no edge in). */
export function stepConfidence(chain: PathChain, i: number): Confidence | null {
  return i > 0 ? (chain.steps[i]?.confidence ?? null) : null;
}
