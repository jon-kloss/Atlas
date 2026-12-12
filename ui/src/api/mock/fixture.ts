// Fixtures for the mock backend, typed by the generated bindings: a change
// to a Rust type breaks this file at compile time. Plain data, no behaviour.

import type { Envelope, NodeRef, Snapshot } from "../bindings.ts";
import { EMPTY_SNAPSHOT } from "../../state/reduce.ts";

export interface Scenario {
  /** What `getSnapshot` and `subscribe` return first. */
  snapshot: Snapshot;
  /** Sent after `subscribe`, in order. May hold stale and gapped `seq`. */
  script: Envelope[];
  /** The nodes `select` accepts. */
  nodes: NodeRef[];
}

const file = (n: number, name: string, path: string): NodeRef => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "file",
  name,
  path,
});

/** The small mock repository's files. Names are repository text. */
export const SMALL_NODES: NodeRef[] = [
  file(1, "main.rs", "src/main.rs"),
  file(2, "lib.rs", "src/lib.rs"),
  file(3, "<b>not bold</b>.rs", "src/<b>not bold</b>.rs"),
];

export const scenarios: Record<string, Scenario> = {
  small: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: { name: "small", branch: "main", rootLabel: "~/src/small" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready" },
    },
    script: [
      // Already in the snapshot: the client must drop it.
      { seq: 4, event: { type: "hello", seq: 4 } },
      { seq: 6, event: { type: "hello", seq: 5 } },
      { seq: 7, event: { type: "lensChanged", lens: "size" } },
    ],
    nodes: SMALL_NODES,
  },
  // No repository is open: like Rust, everything works but `select`.
  empty: { snapshot: { ...EMPTY_SNAPSHOT }, script: [], nodes: [] },
  // A jump in `seq`, to see the gap report.
  gap: {
    snapshot: { ...EMPTY_SNAPSHOT, seq: 1 },
    script: [
      { seq: 2, event: { type: "hello", seq: 1 } },
      { seq: 9, event: { type: "hello", seq: 1 } },
    ],
    nodes: [],
  },
};
