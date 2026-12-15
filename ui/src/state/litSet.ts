// One owner rule for the lit set (#518). One highlight set exists (#348);
// search (#485), Blast radius (#449) and the later tools all write it, and the
// last to write wins. A writer clears the set only while it still owns it:
// the set on the map carries the label this writer sent. A set another writer
// lit since (a different label) is never cleared by this one.
//
// Use one writer per tool: `const lit = useRef(litWriter())`, `lit.light(...)`
// to write, `lit.release()` to clear what is yours.

import type { NodeId } from "../api/bindings.ts";
import { api } from "../api/client";
import { stillOwns } from "./litOwner.ts";
import { atlasStore, type AtlasStore } from "./store";

export interface LitWriter {
  /** Light a set and take ownership of it. */
  light(label: string, nodes: NodeId[], tiers?: number[] | null): Promise<void>;
  /** Clear the set if this writer still owns it; otherwise leave it. */
  release(): void;
}

export function litWriter(store: AtlasStore = atlasStore): LitWriter {
  let mine: string | null = null;
  return {
    light(label, nodes, tiers) {
      mine = label;
      return api.setHighlight(label, nodes, tiers);
    },
    release() {
      const label = mine;
      mine = null;
      if (!stillOwns(store.getState().mirror?.highlight, label)) return;
      void api.clearHighlight().catch((e: unknown) => console.warn("atlas: could not clear the highlight", e));
    },
  };
}
