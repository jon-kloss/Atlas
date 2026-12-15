// What the inspector's Overview says, as pure functions (#138). No React, so
// Node's test runner loads it. Strings come from strings.ts; repository text
// (names, paths, signatures) is passed through and never built into markup.

import type { FileKind, LanguageShare, LensValue, NodeListFrame, SymbolRow } from "../api/client.ts";
import { inspectorStrings as t } from "../strings.ts";

/** A count with thousands separators, the same on every machine. */
export function formatCount(n: number): string {
  return Math.trunc(n).toLocaleString("en-US");
}

/** Bytes as B, KB, MB or GB (powers of 1024), one decimal above bytes. */
export function formatBytes(n: number): string {
  if (n < 1024) return `${formatCount(n)} B`;
  const units = ["KB", "MB", "GB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}

/** The kind of file with the shape of its building (SDD 4.1). */
export function kindOfFileLabel(kind: FileKind): string {
  return t.fileKind[kind];
}

/** One lens value as a line of text; `null` when there is no value. */
export function lensLine(v: LensValue, kind: FileKind): string | null {
  if (v.value == null) return null;
  if (v.lens === "size") {
    return kind === "asset" ? t.lensSizeBytes(formatBytes(v.value)) : t.lensSizeLines(formatCount(v.value));
  }
  const name = t.lensName[v.lens];
  const unit = t.lensHeightUnit[v.lens];
  return v.class != null
    ? t.lensClassValue(name, v.class, formatCount(v.value), unit)
    : t.lensGraphValue(name, formatCount(v.value), unit);
}

/**
 * `path` cut to at most `max` characters with the middle replaced by an
 * ellipsis, keeping the start and the file name end. Counts code points, so
 * it never splits one.
 */
export function middleEllipsis(path: string, max = 48): string {
  const chars = Array.from(path);
  if (chars.length <= max || max < 3) return path;
  const keep = max - 1;
  const tail = Math.ceil(keep * 0.6);
  const head = keep - tail;
  return `${chars.slice(0, head).join("")}…${chars.slice(chars.length - tail).join("")}`;
}

/** The kinds of symbol in the order of the code in a node-list row's `flags`. */
export const SYMBOL_KINDS = [
  "function",
  "method",
  "class",
  "struct",
  "trait",
  "interface",
  "enum",
  "constant",
  "type",
] as const;

/**
 * The rows of a `listSymbols` frame: depth in the low four bits of `flags`,
 * kind of symbol in the high four, `value` the start line. The end line is
 * not in the frame; it is the start line.
 */
export function symbolRowsOf(frame: NodeListFrame): SymbolRow[] {
  return frame.rows.map((r) => ({
    id: r.id,
    name: r.name,
    subkind: SYMBOL_KINDS[r.flags >> 4] ?? "function",
    startLine: r.value,
    endLine: r.value,
    depth: r.flags & 15,
  }));
}

/** The kinds that hold methods: a heavier rule is drawn above them. */
export function isContainerKind(subkind: string): boolean {
  return subkind === "class" || subkind === "struct" || subkind === "trait" || subkind === "interface";
}

/** Whether row `i` starts a new top-level group (a heavier rule above it). */
export function startsGroup(rows: readonly SymbolRow[], i: number): boolean {
  return i > 0 && rows[i].depth === 0 && (isContainerKind(rows[i].subkind) || rows[i - 1].depth > 0);
}

/**
 * Keeps only the answer that is for the latest request. `begin` returns a
 * ticket; `current(ticket)` is true until another `begin`.
 */
export function createLatest(): { begin: () => number; current: (ticket: number) => boolean } {
  let latest = 0;
  return {
    begin: () => (latest += 1),
    current: (ticket) => ticket === latest,
  };
}

/**
 * A count sent as text (a 64-bit number never crosses the JSON boundary as a
 * number) with thousands separators. Text that is not a whole number is
 * returned as it is.
 */
export function formatCountText(n: string): string {
  if (!/^\d+$/.test(n)) return n;
  return BigInt(n).toLocaleString("en-US");
}

/** One file of a ranked list. */
export interface RankedRow {
  id: string;
  /** Path relative to the repository, repository text. */
  path: string;
  /** The lens value; 0 under the Structure lens. */
  value: number;
}

/** The rows of a `listRankedFiles` frame, in the order Rust sent them. */
export function rankedRowsOf(frame: NodeListFrame): RankedRow[] {
  return frame.rows.map((r) => ({ id: r.id, path: r.name, value: r.value }));
}

/**
 * The share of a language in the lines of its container, as a percentage with
 * no decimals (`<1%` below one in a hundred). Counts come as text and can be
 * beyond 2^53, so the maths is on BigInt; zero total gives `0%`.
 */
export function sharePercent(lines: string, total: string): string {
  if (!/^\d+$/.test(lines) || !/^\d+$/.test(total)) return "0%";
  const l = BigInt(lines);
  const t = BigInt(total);
  if (t === 0n || l === 0n) return "0%";
  const pct = (l * 100n) / t;
  return pct === 0n ? "<1%" : `${pct}%`;
}

/**
 * The shares of `languages` as percentages that add up to 100 (largest
 * remainder), so the table never reads 99%. Counts are BigInt text; a share
 * below one in a hundred that gets no extra point stays `<1%`. When the rows
 * do not add up to the total, or a count is not a number, each share is
 * floored on its own (`sharePercent`).
 */
export function sharePercents(lines: readonly string[], total: string): string[] {
  const plain = lines.map((l) => sharePercent(l, total));
  if (!/^\d+$/.test(total) || lines.some((l) => !/^\d+$/.test(l))) return plain;
  const t = BigInt(total);
  const ls = lines.map((l) => BigInt(l));
  if (t === 0n || ls.reduce((a, b) => a + b, 0n) !== t) return plain;
  const floors = ls.map((l) => (l * 100n) / t);
  let left = 100 - floors.reduce((a, b) => a + Number(b), 0);
  const order = ls
    .map((l, i) => ({ i, rem: (l * 100n) % t }))
    .filter((r) => r.rem > 0n && floors[r.i] > 0n)
    .sort((a, b) => (a.rem === b.rem ? a.i - b.i : a.rem > b.rem ? -1 : 1));
  for (const r of order) {
    if (left <= 0) break;
    floors[r.i] += 1n;
    left -= 1;
  }
  return floors.map((p, i) => (ls[i] === 0n ? "0%" : p === 0n ? "<1%" : `${p}%`));
}

/** Languages with their shares in text, most lines first, as Rust sends them. */
export function languageRows(languages: readonly LanguageShare[], totalLines: string) {
  const shares = sharePercents(languages.map((l) => l.lines), totalLines);
  return languages.map((l, i) => ({
    name: l.name,
    files: formatCount(l.files),
    lines: formatCountText(l.lines),
    share: shares[i],
  }));
}
