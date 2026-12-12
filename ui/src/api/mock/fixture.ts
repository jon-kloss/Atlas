// Fixtures for the mock backend, typed by the generated bindings: a change
// to a Rust type breaks this file at compile time. Plain data, no behaviour.
//
// `Snapshot` has only `seq` today; the repository fields (units, modules,
// files, symbols) arrive with #124 and the fixture grows with them.

import type { Envelope, Snapshot } from "../bindings.ts";

export interface Scenario {
  /** What `getSnapshot` and `subscribe` return; null makes both fail. */
  snapshot: Snapshot | null;
  /** Sent after `subscribe`, in order. May hold stale and gapped `seq`. */
  script: Envelope[];
}

export const scenarios: Record<string, Scenario> = {
  small: {
    snapshot: { seq: 5 },
    script: [
      // Already in the snapshot: the client must drop it.
      { seq: 4, event: { type: "hello", seq: 4 } },
      { seq: 6, event: { type: "hello", seq: 5 } },
      { seq: 7, event: { type: "hello", seq: 5 } },
    ],
  },
  // No repository is open.
  empty: { snapshot: null, script: [] },
  // A jump in `seq`, to see the gap report.
  gap: {
    snapshot: { seq: 1 },
    script: [
      { seq: 2, event: { type: "hello", seq: 1 } },
      { seq: 9, event: { type: "hello", seq: 1 } },
    ],
  },
};
