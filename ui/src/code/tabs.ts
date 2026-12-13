// The code panel's open files (#143, SDD 13.1): at most 20 tabs. Opening one
// more closes the least recently used tab that has no unsaved changes; when
// every tab has unsaved changes nothing is closed and the file is refused.
// Pure: no DOM, no CodeMirror.

export const MAX_TABS = 20;

export interface OpenTab {
  /** The file's node id. */
  node: string;
  /** Repository text: insert as text, never as HTML. */
  name: string;
  path: string | null;
  /** When the tab was last shown or opened (any increasing number). */
  lastUsed: number;
  /** Unsaved changes (#144); always false in this story. */
  dirty: boolean;
}

export type OpenResult =
  | { ok: true; tabs: OpenTab[]; /** The tab that was closed to make room. */ closed: string | null }
  | { ok: false; reason: "allUnsaved" };

/**
 * Opens (or touches) the tab for `entry`. A file already open only gets its
 * `lastUsed` moved up. Returns a new list; the input is not changed.
 */
export function openTab(
  tabs: readonly OpenTab[],
  entry: Omit<OpenTab, "lastUsed" | "dirty"> & Partial<Pick<OpenTab, "dirty">>,
  now: number,
): OpenResult {
  const at = tabs.findIndex((t) => t.node === entry.node);
  if (at >= 0) {
    const next = tabs.slice();
    next[at] = { ...tabs[at], lastUsed: now };
    return { ok: true, tabs: next, closed: null };
  }
  let next = tabs.slice();
  let closed: string | null = null;
  if (next.length >= MAX_TABS) {
    let victim = -1;
    next.forEach((t, i) => {
      if (!t.dirty && (victim < 0 || t.lastUsed < next[victim].lastUsed)) victim = i;
    });
    if (victim < 0) return { ok: false, reason: "allUnsaved" };
    closed = next[victim].node;
    next = next.filter((_, i) => i !== victim);
  }
  next.push({ node: entry.node, name: entry.name, path: entry.path, lastUsed: now, dirty: entry.dirty ?? false });
  return { ok: true, tabs: next, closed };
}

/** The list without the tab for `node`. */
export function closeTab(tabs: readonly OpenTab[], node: string): OpenTab[] {
  return tabs.filter((t) => t.node !== node);
}

/** The nodes of the `keep` most recently used tabs. */
export function mostRecent(tabs: readonly OpenTab[], keep: number): Set<string> {
  return new Set(
    tabs
      .slice()
      .sort((a, b) => b.lastUsed - a.lastUsed)
      .slice(0, keep)
      .map((t) => t.node),
  );
}
