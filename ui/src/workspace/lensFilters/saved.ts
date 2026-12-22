import { type KeyValue, repoKey } from "../../search/recent.ts";
import { type Group, validTree } from "./rules.ts";

export type Preset = { name: string; group: Group };
export const keyFor = (name: string, rootLabel: string) => "atlas.lens.filters.v1:" + repoKey(name, rootLabel);
export const MAX_NAME = 64;

export function readSaved(store: KeyValue | null, key: string): Preset[] | null {
  if (!store) return null;
  try {
    const raw = store.getItem(key);
    if (raw === null) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return null;
    const names = new Set<string>();
    for (const item of parsed) {
      if (!item || typeof item.name !== "string" || !item.name.trim() || item.name !== item.name.trim() ||
        item.name.length > MAX_NAME || names.has(item.name) || !validTree(item.group)) return null;
      names.add(item.name);
    }
    return parsed;
  } catch {
    return null;
  }
}

export function writeSaved(store: KeyValue | null, key: string, items: Preset[]) {
  if (!store) return false;
  try {
    store.setItem(key, JSON.stringify(items));
    return true;
  } catch {
    return false;
  }
}
