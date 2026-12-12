// The only module components import to reach Rust. `api` uses the Tauri
// backend inside the shell and the mock elsewhere; the choice is made once,
// on first use. The mock is loaded with a dynamic import, so it is its own
// chunk and never loads inside the shell.

import type { Envelope, Snapshot } from "./bindings.ts";
import type { ApiBackend } from "./backend.ts";
import { chooseBackend } from "./choose.ts";
import { createEnvelopeFilter } from "./subscription.ts";
import { inShell } from "../shell.ts";

export type { ApiError, ApiEvent, Envelope, ErrorCode, Snapshot } from "./bindings.ts";
export { ApiFailure } from "./backend.ts";

export interface Api {
  getSnapshot(): Promise<Snapshot>;
  /**
   * Resolves with the snapshot, then calls `onEnvelope` for each later event,
   * in rising `seq`. Envelopes already in the snapshot are dropped; a gap is
   * reported once to the console.
   */
  subscribe(onEnvelope: (envelope: Envelope) => void): Promise<Snapshot>;
}

async function load(): Promise<ApiBackend> {
  const choice = chooseBackend(inShell(), window.location.search);
  if (choice.kind === "tauri") {
    return (await import("./tauri.ts")).createTauriBackend();
  }
  return (await import("./mock/index.ts")).createMockBackend(choice.scenario);
}

/** Wraps a backend with the subscription contract. */
export function createApi(backend: Promise<ApiBackend> | ApiBackend): Api {
  return {
    async getSnapshot() {
      return (await backend).getSnapshot();
    },
    async subscribe(onEnvelope) {
      const filter = createEnvelopeFilter(onEnvelope);
      const snapshot = await (await backend).subscribe((e) => filter.push(e));
      filter.open(snapshot.seq);
      return snapshot;
    },
  };
}

let chosen: Promise<ApiBackend> | undefined;

// A failed chunk load is not cached: the next call tries again.
function backend(): Promise<ApiBackend> {
  return (chosen ??= load().catch((e: unknown) => {
    chosen = undefined;
    throw e;
  }));
}

export const api: Api = createApi({
  getSnapshot: async () => (await backend()).getSnapshot(),
  subscribe: async (cb) => (await backend()).subscribe(cb),
});
