// The subscription contract, shared by both backends (SDD 18.8: Rust is the
// source of truth). `subscribe` resolves with the snapshot, then delivers
// envelopes with rising `seq`. Any envelope at or below the snapshot's `seq`
// is already in the snapshot and is dropped. A jump of more than one is
// reported once to the console: `seq` is one counter for the whole app run,
// so another webview's events cause gaps and a gap is not a lost event.

import type { Envelope } from "./bindings.ts";

export interface EnvelopeFilter {
  /** Call before `subscribe` resolves, or after: envelopes are held until then. */
  push(envelope: Envelope): void;
  /** Call with the snapshot's `seq` once `subscribe` resolved. */
  open(snapshotSeq: number): void;
}

export function createEnvelopeFilter(
  deliver: (envelope: Envelope) => void,
  warn: (message: string) => void = (m) => console.warn(m),
): EnvelopeFilter {
  let floor: number | null = null;
  let held: Envelope[] = [];
  let last = 0;
  let warned = false;

  const accept = (envelope: Envelope) => {
    if (envelope.seq <= last) return; // duplicate or out of order
    if (!warned && last > 0 && envelope.seq > last + 1) {
      warned = true;
      warn(`api: event stream gap, seq ${last} then ${envelope.seq}`);
    }
    last = envelope.seq;
    deliver(envelope);
  };

  return {
    push(envelope) {
      if (floor === null) held.push(envelope);
      else if (envelope.seq > floor) accept(envelope);
    },
    open(snapshotSeq) {
      floor = snapshotSeq;
      last = snapshotSeq;
      const pending = held;
      held = [];
      for (const envelope of pending) {
        if (envelope.seq > snapshotSeq) accept(envelope);
      }
    },
  };
}
