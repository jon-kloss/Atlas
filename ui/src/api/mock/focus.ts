// The mock's focus (#536): what a selection lights, from the mock's
// connections (links.ts), the way crates/atlas-app/src/session/focus_links.rs
// builds it: the selection's own files plus every file at the far end of a
// connection that leaves it; Possible ones only with the toggle; changes-with
// pairs never (history, not code). The mock draws no ribbons: one per far
// file, never grouped.

import type { FocusLit, NodeId, NodeRef } from "../bindings.ts";
import { mockEdges } from "./links.ts";

export interface MockFocus {
  files: NodeId[];
  lit: FocusLit;
}

export function mockFocus(
  nodes: readonly NodeRef[],
  id: NodeId,
  includePossible: boolean,
  manyImports: boolean,
): MockFocus | null {
  const node = nodes.find((n) => n.id === id);
  if (!node) return null;
  const files = nodes.filter((n) => n.kind === "file");
  // A symbol stands for the first file, a container for every file (as the
  // mock's connection queries do).
  const inside =
    node.kind === "file"
      ? new Set([files.indexOf(node)])
      : node.kind === "symbol"
        ? new Set(files.length > 0 ? [0] : [])
        : new Set(files.map((_, i) => i));
  const uses = new Set<number>();
  const usedBy = new Set<number>();
  for (const e of mockEdges(files.length, manyImports)) {
    if (e.kind === "changesWith") continue;
    if (!includePossible && e.confidence === "possible") continue;
    if (inside.has(e.src) && !inside.has(e.dst)) uses.add(e.dst);
    if (inside.has(e.dst) && !inside.has(e.src)) usedBy.add(e.src);
  }
  const lit = new Set([...inside, ...uses, ...usedBy]);
  return {
    files: [...lit].sort((a, b) => a - b).map((i) => files[i].id),
    lit: {
      node: id,
      uses: uses.size,
      usedBy: usedBy.size,
      ribbons: new Set([...uses, ...usedBy]).size,
      grouped: false,
      symbol: false,
    },
  };
}
