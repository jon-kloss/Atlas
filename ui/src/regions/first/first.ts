// What the first-launch panel shows, decided from the mirror (#137). Pure, so
// Node's test runner loads it.

import type { DropNotice, IndexState, RepoInfo } from "../../api/bindings.ts";
import { firstStrings } from "../../strings.ts";

/** `full`: no repository is open. `compact`: the open one has no files. */
export type FirstMode = "full" | "compact" | null;

/**
 * Which version of the panel to show. Not while a repository is opening or
 * has files: SDD 17.3 shows the drop target only when none is open, and SDD
 * 21 over an empty one.
 */
export function firstMode(repo: RepoInfo | null, index: IndexState): FirstMode {
  if (repo == null) return index.phase === "noRepo" ? "full" : null;
  return index.phase === "ready" && index.done === 0 ? "compact" : null;
}

/** The words for a refused drop. */
export function noticeText(notice: DropNotice): string {
  return firstStrings.notice[notice];
}

/** How long a refused drop's notice stays, ms. */
export const NOTICE_MS = 6000;

/** The row to focus after the arrow key `key` from row `i` of `n` (wraps at the ends, never into nothing). */
export function nextRow(i: number, n: number, key: string): number {
  if (n <= 0) return -1;
  switch (key) {
    case "ArrowDown":
      return (i + 1) % n;
    case "ArrowUp":
      return (i - 1 + n) % n;
    case "Home":
      return 0;
    case "End":
      return n - 1;
    default:
      return i;
  }
}
