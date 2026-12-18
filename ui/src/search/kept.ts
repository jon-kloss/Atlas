// Results kept on the map (#485, decision 0038): which files a result list
// lights and at what tier, and who owns the highlight set. Pure, so Node can
// test it.
//
// One highlight set exists (#348). The search box, the Blast radius tool
// (#449) and later tools all write it; the last to write wins, and each tool
// clears only what is its own. Ownership is the label: the legend's set is
// "kept by search" while its label is the label the search sent. A blast
// radius lit afterwards has another label, so a later Clear or Esc from the
// search never wipes it.

import type { Highlight, NameHit, NodeId, Strength, TextColumn, TextHit, TopicHit } from "../api/bindings.ts";
import { searchResults as text } from "../strings/search-results.ts";

/** Nodes to light and a tier each (0 brightest), for `setHighlight`. */
export interface Light {
  nodes: NodeId[];
  tiers: number[];
  /** Symbol ids remain the native search targets. Blocks use their containing paths. */
  symbolPaths?: ReadonlyMap<NodeId, string>;
}

export const STRENGTH_TIER: Record<Strength, number> = { strong: 0, likely: 1, mentioned: 2 };
export const STRENGTHS: readonly Strength[] = ["strong", "likely", "mentioned"];
export const COLUMNS: readonly TextColumn[] = ["ident", "comment", "string"];

/** Topic matches: strong files brightest, mentioned ones faintest. */
export function topicLight(hits: readonly TopicHit[]): Light {
  return { nodes: hits.map((h) => h.file), tiers: hits.map((h) => STRENGTH_TIER[h.strength]) };
}

/** Text matches: the files holding them, once each, all at the brightest tier. */
export function textLight(hits: readonly TextHit[]): Light {
  const files = [...new Set(hits.map((h) => h.file))];
  return { nodes: files, tiers: files.map(() => 0) };
}

/** Name matches: each node once, at the brightest tier. */
export function nameLight(hits: readonly NameHit[]): Light {
  const ids = [...new Set(hits.map((h) => h.id))];
  const symbolPaths = new Map<NodeId, string>();
  for (const h of hits) if (h.kind === "symbol" && h.path) symbolPaths.set(h.id, h.path);
  return { nodes: ids, tiers: ids.map(() => 0), ...(symbolPaths.size ? { symbolPaths } : {}) };
}

/** Text hits that have a word in one of the shown kinds; no kinds chosen shows all. */
export function filterText(hits: readonly TextHit[], shown: ReadonlySet<TextColumn>): TextHit[] {
  return shown.size === 0 ? [...hits] : hits.filter((h) => h.columns.some((c) => shown.has(c)));
}

/** Topic hits of the shown strengths; none chosen shows all. */
export function filterTopic(hits: readonly TopicHit[], shown: ReadonlySet<Strength>): TopicHit[] {
  return shown.size === 0 ? [...hits] : hits.filter((h) => shown.has(h.strength));
}

/**
 * Whether a plain query is asked of the topic table as well as the names:
 * one word of at least three letters (a path, a dotted name or a phrase is a
 * name, not a topic).
 */
export function isTopicQuery(raw: string): boolean {
  const q = raw.trim();
  return q.length >= 3 && !/[\s/.:@\\]/.test(q);
}

/** The legend label of what the search kept. */
export function keptLabel(kind: "topic" | "text" | "names", query: string): string {
  return text.label[kind](query.trim());
}

/** Is `highlight` the set the search kept under `label`? */
export function isKept(highlight: Pick<Highlight, "label"> | null | undefined, label: string | null): boolean {
  return label != null && highlight != null && highlight.label === label;
}

// The label of the set the search last kept. One per page, like the set.
let keptNow: string | null = null;
export const setKeptLabel = (label: string | null): void => {
  keptNow = label;
};
export const getKeptLabel = (): string | null => keptNow;
/** Is what the legend shows the set the search kept? */
export const searchOwns = (highlight: Pick<Highlight, "label"> | null | undefined): boolean => isKept(highlight, keptNow);
