// What the status area says, as pure functions of the mirrored state (#136,
// SDD 17.1 and 17.3). No React, so Node's test runner loads it directly.
// Strings come from strings.ts; repository text is never built in here.

import type { History, IndexStage, IndexState, Links, RepoInfo } from "../../api/bindings.ts";
import { statusStrings as t } from "../../strings.ts";

/** A number with thousands separators, the same on every machine. */
export function formatCount(n: number): string {
  return Math.trunc(n).toLocaleString("en-US");
}

export type StatusKind = "none" | "indexing" | "ready" | "updating" | "error";

export interface StatusLine {
  kind: StatusKind;
  /** The visible text. */
  text: string;
  /**
   * What a screen reader hears. It changes only when the phase or the stage
   * does, so a count that moves ten times a second says nothing new.
   */
  announce: string;
}

/** The on-screen name of a stage (SDD 18.2). */
export function stageName(stage: IndexStage): string {
  return t.stage[stage];
}

/** What Ready adds about the connections (#422), or `null`. */
function linksWork(links: Links | undefined): string | null {
  if (links == null) return null;
  switch (links.phase) {
    case "resolving":
      return t.links.resolving;
    case "updating":
      return t.links.updating;
    case "ready":
      return links.measuresCurrent ? null : t.links.measuring;
    case "off":
      return null;
  }
}

/** What Ready adds about the git history (#443), or `null`. */
function historyWork(history: History | undefined): string | null {
  if (history == null) return null;
  switch (history.phase) {
    case "reading":
      return history.commits > 0
        ? t.history.reading(formatCount(history.commits))
        : t.history.readingStart;
    case "blaming":
      return history.blameTotal > 0
        ? t.history.blame(formatCount(history.blameDone), formatCount(history.blameTotal))
        : t.history.blameStart;
    case "failed":
      return t.history.failed;
    case "off":
    case "ready":
    case "noGit":
      return null;
  }
}

/**
 * The status line. `links` (#422) adds to Ready while the connections are
 * found after the city is shown, followed through a change on disk, or
 * measured; `history` (#443) while the git history is read.
 */
export function statusLine(
  index: IndexState,
  repo: RepoInfo | null,
  links?: Links,
  history?: History,
): StatusLine {
  switch (index.phase) {
    case "noRepo":
      return { kind: "none", text: repo ? t.indexing : t.noRepository, announce: "" };
    case "indexing": {
      const stage = index.stage;
      if (stage == null) return { kind: "indexing", text: t.indexing, announce: t.indexing };
      const name = stageName(stage);
      const announce = t.indexingStage(name);
      const done = formatCount(index.done);
      const text =
        index.total != null
          ? t.indexingCount(name, done, formatCount(index.total))
          : index.done > 0
            ? t.indexingDone(name, done)
            : announce;
      return { kind: "indexing", text, announce };
    }
    case "ready": {
      // Ready ends with the file count in `done`; a state with none says Ready.
      const work = [linksWork(links), historyWork(history)].filter((w) => w != null).join(", ");
      if (work !== "" && index.done > 0) {
        return { kind: "ready", text: t.readyLinks(formatCount(index.done), index.done, work), announce: t.readyEmpty };
      }
      const text = index.done > 0 ? t.ready(formatCount(index.done), index.done) : t.readyEmpty;
      return { kind: "ready", text, announce: t.readyEmpty };
    }
    case "updating":
      return { kind: "updating", text: t.updating, announce: t.updating };
    case "error":
      return { kind: "error", text: t.indexError, announce: t.indexError };
  }
}

/** "12 parse problems", or `null` when there are none. */
export function problemsLabel(count: number): string | null {
  return count > 0 ? t.problemCount(formatCount(count), count) : null;
}

/**
 * What the SCIP index of the open repository gave (#457), or `null` when
 * none is given. The reason is Atlas's own text; the file name is put in as
 * text by React.
 */
export function scipLabel(links: Links | undefined): string | null {
  const s = links?.scip;
  if (s == null) return null;
  switch (s.phase) {
    case "reading":
      return t.scip.reading(s.file);
    case "importing":
      return t.scip.importing(s.file);
    case "used": {
      const parts = [t.scip.used(formatCount(s.used), formatCount(s.documents), s.documents)];
      if (s.stale > 0) parts.push(t.scip.stale(formatCount(s.stale)));
      if (s.empty > 0) parts.push(t.scip.empty(formatCount(s.empty)));
      const used = parts.join(", ");
      return s.replaced > 0 ? `${used}; ${t.scip.replaced(formatCount(s.replaced), s.replaced)}` : used;
    }
    case "refused":
      return t.scip.refused(s.reason ?? "");
    case "dropped":
      return t.scip.dropped;
  }
}

/** "60 fps", from the meter's value. */
export function frameRateLabel(fps: number): string {
  return t.frameRate(Math.round(fps));
}

export type NoticeId = "not-git" | "low-power" | "index-error" | "short-history";

/** `2024-03-01` from seconds since 1970, in UTC, the same on every machine. */
export function historyDate(seconds: number): string {
  return new Date(seconds * 1000).toISOString().slice(0, 10);
}

/**
 * SDD 17.3: the history of a shallow or partial clone stops early. True
 * once the run has ended and the history is not whole.
 */
export function historyIsShort(history: History | undefined): boolean {
  // `complete` is only known when the run ends: not while blame is under way.
  return history != null && history.phase === "ready" && !history.complete;
}

/**
 * The notices to show now, in order. `not-git` waits for the index to leave
 * its first phase: Rust says what Git found a moment after it opens the
 * folder, and until then the default would read as "not a repository".
 */
export function activeNotices(
  index: IndexState,
  repo: RepoInfo | null,
  lowPower: boolean,
  history?: History,
): NoticeId[] {
  const out: NoticeId[] = [];
  if (index.phase === "error") out.push("index-error");
  if (repo != null && repo.git === "none" && index.phase !== "indexing" && index.phase !== "noRepo") {
    out.push("not-git");
  }
  if (repo != null && repo.git !== "none" && historyIsShort(history)) out.push("short-history");
  if (lowPower) out.push("low-power");
  return out;
}

/** Rows to draw for a list of `total` rows of `rowHeight` pixels. */
export interface Window {
  /** First row to draw. */
  first: number;
  /** One past the last row to draw. */
  end: number;
  /** Pixels above the first drawn row. */
  offset: number;
  /** Pixels the whole list takes. */
  height: number;
}

/**
 * The rows visible in a viewport of `viewport` pixels scrolled by `scrollTop`,
 * with `overscan` extra rows each side. At most `viewport / rowHeight + 2 *
 * overscan + 1` rows, whatever `total` is.
 */
export function visibleWindow(
  total: number,
  scrollTop: number,
  viewport: number,
  rowHeight: number,
  overscan = 4,
): Window {
  const height = total * rowHeight;
  if (total <= 0 || rowHeight <= 0 || viewport <= 0) return { first: 0, end: 0, offset: 0, height };
  const top = Math.min(Math.max(scrollTop, 0), Math.max(height - viewport, 0));
  const first = Math.max(Math.floor(top / rowHeight) - overscan, 0);
  const end = Math.min(Math.ceil((top + viewport) / rowHeight) + overscan, total);
  return { first, end, offset: first * rowHeight, height };
}
