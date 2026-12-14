// Recent searches, per user and per repository. Kept in the webview's own
// storage on this machine: never in the repository, never sent anywhere.
// The key names the repository by a hash, not by its path. Pure apart from
// the storage it is given, so Node can test it.

/** Searches remembered per repository. */
export const MAX_RECENT = 10;
const PREFIX = "atlas.search.recent.v1:";

/** The part of `Storage` this uses; tests pass a plain object. */
export interface KeyValue {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

/** FNV-1a over UTF-16 code units, as 8 hex digits. Not secret, just short. */
export function repoKey(name: string, rootLabel: string): string {
  let h = 0x811c9dc5;
  const s = `${name}\u0000${rootLabel}`;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return PREFIX + h.toString(16).padStart(8, "0");
}

/** The remembered searches, newest first; nothing when storage fails or holds junk. */
export function loadRecent(store: KeyValue | null, key: string): string[] {
  if (store == null) return [];
  try {
    const raw = store.getItem(key);
    const parsed: unknown = raw == null ? [] : JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((q): q is string => typeof q === "string").slice(0, MAX_RECENT) : [];
  } catch {
    return [];
  }
}

/** `query` first, without a repeat of it, at most `MAX_RECENT`. */
export function withRecent(list: readonly string[], query: string): string[] {
  const q = query.trim();
  if (q === "") return [...list];
  return [q, ...list.filter((x) => x !== q)].slice(0, MAX_RECENT);
}

/** Remembers `query`; returns the new list. Storage that fails is ignored. */
export function rememberRecent(store: KeyValue | null, key: string, query: string): string[] {
  const next = withRecent(loadRecent(store, key), query);
  try {
    store?.setItem(key, JSON.stringify(next));
  } catch {
    // Private mode or a full store: the list lives for this page only.
  }
  return next;
}

/** The page's storage, or null where it is not allowed. */
export function pageStorage(): KeyValue | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

/** Forgets every search of this repository. Storage that fails is ignored. */
export function clearRecent(store: KeyValue | null, key: string): void {
  try {
    store?.setItem(key, "[]");
  } catch {
    // Nothing kept to clear.
  }
}
