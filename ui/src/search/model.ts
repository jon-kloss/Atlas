// The search box's list as data: groups, their rows, the "show all" row, and
// moving through them with the keys. Pure, so Node can test it.

import type { NameHit, Strength, StrengthCounts, TextHit, TopicHit } from "../api/bindings.ts";
import type { Command } from "./commands.ts";

/** Rows shown per group before "show all" (plan default; the SDD sets none). */
export const ROWS_PER_GROUP = 8;
/** Landmarks the empty box lists (SDD 10: "the ten highest-reach buildings"). */
export const LANDMARKS = 10;

export type GroupId =
  | "recent"
  | "landmarks"
  | "files"
  | "symbols"
  | "commands"
  | "text"
  | "topic-strong"
  | "topic-likely"
  | "topic-mentioned";

export type Row =
  | { type: "node"; key: string; hit: NameHit }
  | { type: "text"; key: string; hit: TextHit }
  | { type: "topic"; key: string; hit: TopicHit }
  | { type: "recent"; key: string; query: string }
  | { type: "command"; key: string; command: Command }
  | { type: "more"; key: string; group: GroupId; hidden: number };

export interface Group {
  id: GroupId;
  rows: Row[];
  /** Matches the back end counted for the group beyond those sent, if known. */
  more: boolean;
}

export interface ListInput {
  /** Name hits, in the back end's order (files and symbols mixed). */
  hits: readonly NameHit[];
  /** The answer had more hits than it sent. */
  truncated: boolean;
  commands: readonly Command[];
  recent: readonly string[];
  /** The empty box: hits are the landmarks, recent searches come first. */
  empty: boolean;
  /** Groups the user opened with "show all". */
  expanded: ReadonlySet<GroupId>;
  /** Topic matches for a plain word (#485), already filtered; listed after the names. */
  topic?: readonly TopicHit[];
  /** The topic answer was cut short. */
  topicTruncated?: boolean;
}

/** The groups of a `text:` query (#485): the hits, filtered, and nothing else. */
export function buildTextGroups(hits: readonly TextHit[], truncated: boolean, expanded: ReadonlySet<GroupId>): Group[] {
  const rows = hits.map((hit): Row => ({ type: "text", key: `text-${hit.id}`, hit }));
  const g = capped("text", rows, expanded, truncated);
  return g ? [g] : [];
}

const TOPIC_GROUPS = [
  ["strong", "topic-strong"],
  ["likely", "topic-likely"],
  ["mentioned", "topic-mentioned"],
] as const;

function topicGroups(hits: readonly TopicHit[], truncated: boolean, expanded: ReadonlySet<GroupId>): Group[] {
  const out: Group[] = [];
  TOPIC_GROUPS.forEach(([strength, id], i) => {
    const rows = hits
      .filter((h) => h.strength === strength)
      .map((hit): Row => ({ type: "topic", key: `topic-${hit.file}`, hit }));
    // The back end cuts the weakest first: the note goes under the last group.
    const g = capped(id, rows, expanded, truncated && i === TOPIC_GROUPS.length - 1);
    if (g) out.push(g);
  });
  return out;
}

function capped(id: GroupId, rows: Row[], expanded: ReadonlySet<GroupId>, more: boolean): Group | null {
  if (rows.length === 0) return null;
  if (expanded.has(id) || rows.length <= ROWS_PER_GROUP) return { id, rows, more };
  const shown = rows.slice(0, ROWS_PER_GROUP);
  shown.push({ type: "more", key: `more-${id}`, group: id, hidden: rows.length - ROWS_PER_GROUP });
  return { id, rows: shown, more };
}

const nodeRow = (hit: NameHit): Row => ({ type: "node", key: `node-${hit.id}`, hit });

export function buildGroups(input: ListInput): Group[] {
  const { expanded } = input;
  const groups: (Group | null)[] = [];
  if (input.empty) {
    const recent = input.recent.map((query, i): Row => ({ type: "recent", key: `recent-${i}`, query }));
    groups.push(capped("recent", recent, expanded, false));
    const landmarks = input.hits.filter((h) => h.kind === "file").slice(0, LANDMARKS).map(nodeRow);
    // Ten is fewer than eight plus "show all" only by two: list them all.
    groups.push(landmarks.length > 0 ? { id: "landmarks", rows: landmarks, more: false } : null);
    return groups.filter((g): g is Group => g !== null);
  }
  const files = input.hits.filter((h) => h.kind === "file").map(nodeRow);
  const symbols = input.hits.filter((h) => h.kind !== "file").map(nodeRow);
  // The back end says only that the answer as a whole was cut short: the
  // note goes under the last group of names, once.
  groups.push(capped("files", files, expanded, input.truncated && symbols.length === 0));
  groups.push(capped("symbols", symbols, expanded, input.truncated));
  groups.push(...topicGroups(input.topic ?? [], input.topicTruncated ?? false, expanded));
  const commands = input.commands.map((command): Row => ({ type: "command", key: `cmd-${command.id}`, command }));
  groups.push(capped("commands", commands, expanded, false));
  return groups.filter((g): g is Group => g !== null);
}

/** Every row in display order: what the arrow keys move through. */
export function flatRows(groups: readonly Group[]): Row[] {
  return groups.flatMap((g) => g.rows);
}

export type Move = "next" | "prev" | "first" | "last" | "pageDown" | "pageUp";

/**
 * The active row after `move` from `current` in a list of `count` rows;
 * -1 when the list is empty. Up from the first row and down from the last
 * wrap round.
 */
export function moveActive(current: number, count: number, move: Move): number {
  if (count <= 0) return -1;
  const from = current < 0 || current >= count ? -1 : current;
  switch (move) {
    case "next":
      return from + 1 >= count ? 0 : from + 1;
    case "prev":
      return from <= 0 ? count - 1 : from - 1;
    case "first":
      return 0;
    case "last":
      return count - 1;
    case "pageDown":
      return Math.min(count - 1, Math.max(0, from) + ROWS_PER_GROUP);
    case "pageUp":
      return Math.max(0, from - ROWS_PER_GROUP);
  }
}

/**
 * A number of matches for the status line (#521): what the back end found,
 * never the rows listed. `capped`: there may be more.
 */
export interface Count {
  n: number;
  capped: boolean;
}

export const NO_COUNT: Count = { n: 0, capped: false };

export function addCounts(...parts: readonly Count[]): Count {
  return { n: parts.reduce((a, p) => a + p.n, 0), capped: parts.some((p) => p.capped) };
}

/** An answer's own count, never fewer than the hits it sent. */
export function answerCount(a: { hits: readonly unknown[]; total: number; totalCapped: boolean }): Count {
  return { n: Math.max(a.total, a.hits.length), capped: a.totalCapped };
}

/**
 * Text matches after the kind chips: the back end's count with no chip
 * pressed; otherwise the hits left, and more may exist when it sent fewer
 * than it found.
 */
export function textCount(
  a: { hits: readonly unknown[]; total: number; totalCapped: boolean; truncated: boolean },
  shown: number,
  filtered: boolean,
): Count {
  return filtered ? { n: shown, capped: a.truncated } : answerCount(a);
}

/**
 * Topic matches after the strength chips (#521): the back end's count with
 * no chip pressed; otherwise the matches listed, and more may exist when the
 * back end counted more of those strengths than it sent.
 */
export function topicCount(
  a: { hits: readonly unknown[]; total: number; totalCapped: boolean; counts: StrengthCounts },
  chips: ReadonlySet<Strength>,
  shown: number,
): Count {
  if (chips.size === 0) return answerCount(a);
  let found = 0;
  for (const s of chips) found += a.counts[s];
  return { n: shown, capped: found > shown };
}

/** The node a row stands for, if any: what the map previews. */
export function rowNode(row: Row | undefined): NameHit | null {
  return row?.type === "node" ? row.hit : null;
}

/** The node a text or topic row opens: the hit, or the file for a topic. */
export function rowTarget(row: Row | undefined): string | null {
  if (row?.type === "text") return row.hit.id;
  if (row?.type === "topic") return row.hit.file;
  return null;
}

/**
 * How far down the overlay box's open list may reach (#521): above the map
 * corner (minimap and legend) when the box is over it side to side, with
 * `gap` between; null when the corner is not under the box. CSS pixels.
 */
export function listBottom(
  place: { left: number; width: number },
  corner: { top: number; left: number; right: number } | null,
  gap: number,
): number | null {
  if (corner == null || corner.right <= corner.left) return null;
  const clear = place.left >= corner.right + gap || place.left + place.width <= corner.left - gap;
  return clear ? null : Math.max(0, corner.top - gap);
}

/**
 * The closed box's width and the open box's, CSS pixels. The same, so the
 * field does not jump sideways when it opens.
 */
export const BOX_WIDTH = { closed: 520, open: 520, min: 140 } as const;

/**
 * Where the overlay box goes (SDD 17.1, top centre): centred in the window
 * when it fits between the identity bar's right edge and the inspector's
 * left edge (each with `gap`), otherwise as near the centre as that span
 * allows, narrowed to it but never under `BOX_WIDTH.min`. An open tool
 * panel (`panelRight`, its right edge, 0 when none) clears the left side too.
 * `left` and `width` in CSS pixels.
 */
export function searchPlace(
  windowWidth: number,
  identityRight: number,
  inspectorWidth: number,
  gap: number,
  open: boolean,
  panelRight = 0,
): { left: number; width: number } {
  const to = windowWidth - inspectorWidth - gap;
  let from = Math.max(identityRight, panelRight) + gap;
  // Too narrow to clear the panel: overlay it rather than push the box under the inspector.
  if (to - from < BOX_WIDTH.min) from = identityRight + gap;
  const wanted = open ? BOX_WIDTH.open : BOX_WIDTH.closed;
  const width = Math.max(BOX_WIDTH.min, Math.min(wanted, to - from));
  const centred = windowWidth / 2 - width / 2;
  // The right edge never runs under the inspector, even when that pulls the left edge back.
  const left = Math.min(Math.max(from, Math.min(centred, to - width)), to - width);
  return { left: Math.round(left), width: Math.round(width) };
}
