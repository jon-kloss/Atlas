// What the History tab says, as pure functions (#503). No React, so Node's
// test runner loads it. Text comes from strings/history.ts; repository text
// (names, paths) is passed through and never built into markup.

import type { HistoryInfo } from "../../api/client.ts";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Seconds since 1970 as "14 Nov 2023" in UTC, the same on every machine. */
export function formatDate(seconds: number): string {
  const d = new Date(seconds * 1000);
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
}

/** A share (0 to 1; `null` is a share that could not be worked out) as "62%", "<1%" or "0%". */
export function formatShare(share: number | null): string {
  if (share == null || !(share > 0)) return "0%";
  const pct = share * 100;
  return pct < 1 ? "<1%" : `${Math.round(pct)}%`;
}

/** The authors' bar widths, in percent, never negative or over 100. */
export function barWidth(share: number | null): number {
  if (share == null || !(share > 0)) return 0;
  return Math.min(100, Math.max(1, Math.round(share * 100)));
}

/** Whether one author wrote nearly all of it: at least 90% with at least two commits behind it. */
export function soleAuthor(info: HistoryInfo): boolean {
  const a = info.authors[0];
  return info.scope === "file" && a != null && info.commits >= 2 && (a.share ?? 0) >= 0.9;
}
