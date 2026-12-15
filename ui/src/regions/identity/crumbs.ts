// Pure helpers for the identity bar (#130): which segments the breadcrumb
// shows, what they say, and how a long name is cut. No React, no DOM.

import type { Location, NodeRef, ZoomLevel } from "../../api/bindings.ts";

/** The five zoom levels, coarse to fine (SDD 4.2). */
export const LEVELS: readonly ZoomLevel[] = ["systems", "modules", "files", "symbols", "code"];

const LEVEL_NAME: Record<ZoomLevel, string> = {
  systems: "Systems",
  modules: "Modules",
  files: "Files",
  symbols: "Symbols",
  code: "Code",
};

export const levelName = (level: ZoomLevel): string => LEVEL_NAME[level];

/** The level a segment's button flies to: one finer than the segment itself. */
const SEGMENT_LEVEL = {
  unit: "modules",
  module: "files",
  file: "symbols",
  symbol: "code",
} as const satisfies Record<string, ZoomLevel>;

export type SegmentKind = keyof typeof SEGMENT_LEVEL;

export interface Segment {
  kind: SegmentKind;
  node: NodeRef;
  /** Where the segment's button flies to. */
  level: ZoomLevel;
  /** The full text, before any cut. Repository text: insert as text. */
  label: string;
}

/**
 * Keeps the start and the end of `text` and puts one ellipsis between them,
 * so a path stays recognisable at both ends. Counts characters (code
 * points), never splitting a pair. `maxChars` below 1 gives "…".
 */
export function middleEllipsis(text: string, maxChars: number): string {
  const chars = Array.from(text);
  if (chars.length <= maxChars) return text;
  if (maxChars <= 1) return "…";
  const keep = maxChars - 1;
  const head = Math.ceil(keep / 2);
  const tail = keep - head;
  return chars.slice(0, head).join("") + "…" + (tail > 0 ? chars.slice(chars.length - tail).join("") : "");
}

const normalise = (path: string): string => path.replace(/\\/g, "/").replace(/\/+$/, "");

/**
 * What a segment says. A module shows its path inside its unit (the
 * innermost module's path with the unit's path taken off the front); every
 * other node shows its name. A node with no usable path shows its name.
 */
export function segmentLabel(node: NodeRef, parent?: NodeRef | null): string {
  if (node.kind === "module" && node.path) {
    const path = normalise(node.path);
    const base = parent?.path ? normalise(parent.path) : "";
    if (base !== "" && path.startsWith(base + "/")) return path.slice(base.length + 1);
    if (path !== "") return path;
  }
  return node.name;
}

/**
 * The breadcrumb's segments for a location, outermost first; absent ones are
 * left out. A unit with the repository's own name (the root unit) is left
 * out when `repoName` is given: the badge already says it (#489).
 */
export function segments(location: Location, repoName?: string): Segment[] {
  const out: Segment[] = [];
  const unit = location.unit ?? null;
  const rest = Boolean(location.module ?? location.file ?? location.symbol);
  // Only when something follows, so the unit level keeps its crumb.
  if (unit && !(rest && unit.name === repoName)) out.push({ kind: "unit", node: unit, level: SEGMENT_LEVEL.unit, label: segmentLabel(unit) });
  const module = location.module ?? null;
  if (module) {
    out.push({ kind: "module", node: module, level: SEGMENT_LEVEL.module, label: segmentLabel(module, unit) });
  }
  const file = location.file ?? null;
  if (file) out.push({ kind: "file", node: file, level: SEGMENT_LEVEL.file, label: segmentLabel(file) });
  const symbol = location.symbol ?? null;
  if (symbol) out.push({ kind: "symbol", node: symbol, level: SEGMENT_LEVEL.symbol, label: segmentLabel(symbol) });
  return out;
}

/** Longest text a non-final segment shows; the final one gets more (never cut first). */
export const MAX_CHARS = 18;
export const MAX_CHARS_LAST = 36;

/** The text a segment shows: cut in the middle, the last segment least. */
export function shown(segment: Segment, isLast: boolean): string {
  return middleEllipsis(segment.label, isLast ? MAX_CHARS_LAST : MAX_CHARS);
}

/** The accessible name of a segment's button, naming the full text. */
export function segmentName(segment: Segment): string {
  return `Zoom to ${segment.kind} ${segment.label}`;
}

/** The accessible name of a ladder rung's button. */
export const rungName = (level: ZoomLevel): string => `Jump to ${levelName(level)} level`;
