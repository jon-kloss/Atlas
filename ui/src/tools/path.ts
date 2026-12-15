// What the Path between tool (#510) makes of an answer: the paths as chains
// of rows, and the files to light for one. Pure functions, so the Node test
// runner can load them (type stripping only: no enums).

import type { Confidence, NodeId } from "../api/bindings.ts";
import type { LinkRow, LinksFrame } from "../api/frame.ts";

/** The most paths the tool asks for (open question Q15's default). */
export const MAX_PATHS = 20;

/** One path: its files in order, the start first. */
export interface PathChain {
  steps: LinkRow[];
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
 * Whether paths can include Possible connections (#511 adds the argument and
 * the per-step confidence). Flip to true when #511 has merged: the checkbox
 * then replaces the note that Possible connections are left out.
 */
export const PATHS_TAKE_POSSIBLE = false;

const ORDER: readonly Confidence[] = ["possible", "likely", "resolved", "exact"];

/** The weakest confidence among a path's steps, or null when no step has one. */
export function weakestLink(chain: PathChain): Confidence | null {
  let weakest: Confidence | null = null;
  for (const s of chain.steps) {
    if (s.confidence && (weakest === null || ORDER.indexOf(s.confidence) < ORDER.indexOf(weakest))) weakest = s.confidence;
  }
  return weakest;
}
