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

import type { NodeId } from "../api/bindings.ts";
import { api } from "../api/client";
import { stillOwns } from "./litOwner.ts";

/** The label of the set last written by any writer; null once cleared. */
let current: string | null = null;

/** A writer outside `litWriter` (the search box) records its write here, before sending it. */
export function noteLit(label: string | null): void {
  current = label;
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
      return api.setHighlight(label, nodes, tiers);
    },
    release() {
      const label = mine;
      mine = null;
      if (!stillOwns(current, label)) return;
      current = null;
      void api.clearHighlight().catch((e: unknown) => console.warn("atlas: could not clear the highlight", e));
    },
  };
}
