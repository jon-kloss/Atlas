// One owner rule for the lit set (#518). One highlight set exists (#348);
// search (#485), Blast radius (#449) and the later tools all write it, and the
// last to write wins. A writer clears the set only while it still owns it:
// the label of the last set written is still this writer's. Ownership is
// tracked here, at write time, never read back from the mirror, which lags
// the write. A set another writer
// lit since (a different label) is never cleared by this one.
//
// Use one writer per tool: `const lit = useRef(litWriter())`, `lit.light(...)`
// to write, `lit.release()` to clear what is yours.
//
// The search box's kept set (Shift+Enter, #485) sits under the writers'
// sets (#609): a writer that releases the set it owns puts the kept set and
// its label back instead of leaving nothing lit. The kept set is forgotten
// when the search clears it or the legend's Clear is used (`noteLit(null)`).

import type { NodeId } from "../api/bindings.ts";
import { api } from "../api/client";
import { stillOwns } from "./litOwner.ts";
import { atlasStore } from "./store.ts";

/** The label of the set last written by any writer; null once cleared. */
let current: string | null = null;

/** A set the search box kept lit, put back when a writer releases its own. */
export interface KeptSet {
  label: string;
  /** The repository it was kept in (`rootLabel`): never put back in another. */
  repo: string | null;
  nodes: NodeId[];
  tiers: number[] | null;
  symbolPaths?: ReadonlyMap<NodeId, string>;
}
let kept: KeptSet | null = null;
// The native mirror reports counts, while the block view needs file IDs.
// Retain the writer's request only while it owns this repository's set.
let requested: KeptSet | null = null;
export function litFiles(label: string, find: (node: { id: NodeId; path?: string }) => NodeId | undefined) {
  const set = requested ?? kept;
  const files = new Set<NodeId>();
  if (set?.label === label && set.repo === openRepo()) {
    for (const id of set.nodes) {
      const file = find({ id, path: set.symbolPaths?.get(id) });
      if (file) files.add(file);
    }
  }
  return files;
}

/**
 * A writer outside `litWriter` (the search box) records its write here,
 * before sending it. With `keep`, the set is the search's kept set (#609).
 * `null` records a clear and forgets the kept set.
 */
export function noteLit(label: string | null, keep?: Pick<KeptSet, "nodes" | "symbolPaths"> & { tiers?: number[] | null }): void {
  current = label;
  requested = null;
  if (label == null) kept = null;
  else if (keep != null) kept = { label, repo: openRepo(), nodes: [...keep.nodes], tiers: keep.tiers ?? null, symbolPaths: keep.symbolPaths };
}

/** The kept set now, to put back with `restoreKept` if a keep fails (#521). */
export const keptSet = (): KeptSet | null => kept;

/** Puts back the kept set read by `keptSet` before a keep that failed (#521). */
export function restoreKept(set: KeptSet | null): void {
  kept = set;
}

function openRepo(): string | null {
  return atlasStore.getState().mirror?.repo?.rootLabel ?? null;
}

export interface LitWriter {
  /** Light a set and take ownership of it. */
  light(label: string, nodes: NodeId[], tiers?: number[] | null): Promise<void>;
  /** Clear the set if this writer still owns it; otherwise leave it. */
  release(): void;
}

export function litWriter(): LitWriter {
  let mine: string | null = null;
  return {
    light(label, nodes, tiers) {
      mine = label;
      current = label;
      requested = { label, nodes, tiers: tiers ?? null, repo: openRepo() };
      return api.setHighlight(label, nodes, tiers);
    },
    release() {
      const label = mine;
      mine = null;
      if (!stillOwns(current, label)) return;
      const back = kept != null && kept.repo === openRepo() ? kept : null;
      kept = back;
      requested = null;
      if (back != null) {
        current = back.label;
        void api.setHighlight(back.label, back.nodes, back.tiers).catch((e: unknown) => console.warn("atlas: could not put the kept set back", e));
        return;
      }
      current = null;
      void api.clearHighlight().catch((e: unknown) => console.warn("atlas: could not clear the highlight", e));
    },
  };
}
