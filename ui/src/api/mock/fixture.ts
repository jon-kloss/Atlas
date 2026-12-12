// Fixtures for the mock backend, typed by the generated bindings: a change
// to a Rust type breaks this file at compile time. Plain data, no behaviour.

import type { Envelope, IndexStage, IndexState, NodeRef, Snapshot } from "../bindings.ts";
import { EMPTY_SNAPSHOT } from "../../state/reduce.ts";

export interface Scenario {
  /** What `getSnapshot` and `subscribe` return first. */
  snapshot: Snapshot;
  /** Sent after `subscribe`, in order. May hold stale and gapped `seq`. */
  script: Envelope[];
  /** The nodes `select` accepts. */
  nodes: NodeRef[];
  /** Units in the city the minimap shows (#134); default 3. Over 24 they are regions. */
  units?: number;
}

const file = (n: number, name: string, path: string): NodeRef => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "file",
  name,
  path,
});

/** The small mock repository's one unit and module (#129: the mock's location). */
export const SMALL_UNIT: NodeRef = { id: "0000000000000010", kind: "unit", name: "small", path: null };
export const SMALL_MODULE: NodeRef = { id: "0000000000000020", kind: "module", name: "src", path: "src" };

/** The small mock repository's files. Names are repository text. */
export const SMALL_NODES: NodeRef[] = [
  file(1, "main.rs", "src/main.rs"),
  file(2, "lib.rs", "src/lib.rs"),
  file(3, "<b>not bold</b>.rs", "src/<b>not bold</b>.rs"),
];

/** Index state at the start of a run. */
export const INDEXING: IndexState = {
  phase: "indexing",
  stage: "walk",
  done: 0,
  total: null,
  parseProblems: 0,
  error: null,
};

const indexing = (stage: IndexStage, done: number, total: number | null): Envelope["event"] => ({
  type: "indexChanged",
  index: { ...INDEXING, stage, done, total },
});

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
  // A repository opening (#125): the index state names each stage and a
  // count, ends ready, and a rebuild fails with the log path.
  indexing: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      repo: { name: "small", branch: "main", rootLabel: "~/src/small" },
      index: { ...INDEXING },
    },
    script: [
      { seq: 3, event: indexing("walk", 120, 120) },
      { seq: 4, event: indexing("place", 0, null) },
      { seq: 5, event: indexing("parse", 60, 120) },
      { seq: 6, event: indexing("parse", 120, 120) },
      {
        seq: 7,
        event: {
          type: "indexChanged",
          index: { ...INDEXING, phase: "ready", stage: null, done: 120, parseProblems: 2 },
        },
      },
    ],
    nodes: SMALL_NODES,
  },
  // A project with 30 units: the minimap shows regions (#134).
  big: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: { name: "big", branch: "main", rootLabel: "~/src/big" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready" },
    },
    script: [],
    // Thirty files or more: the project opens at the Systems level.
    nodes: Array.from({ length: 30 }, (_, i) => file(i + 1, `file${i + 1}.rs`, `src/file${i + 1}.rs`)),
    units: 30,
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
