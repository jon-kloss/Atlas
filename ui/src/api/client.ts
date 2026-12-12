// The only module components import to reach Rust. `api` uses the Tauri
// backend inside the shell and the mock elsewhere; the choice is made once,
// on first use. The mock is loaded with a dynamic import, so it is its own
// chunk and never loads inside the shell.

import type { Envelope, LensId, MapInsets, MapMode, NodeId, Snapshot, Theme } from "./bindings.ts";
import type { ApiBackend } from "./backend.ts";
import { chooseBackend } from "./choose.ts";
import { createEnvelopeFilter } from "./subscription.ts";
import { inShell } from "../shell.ts";

export type {
  ApiError,
  ApiEvent,
  CameraSummary,
  Envelope,
  ErrorCode,
  IndexState,
  LensId,
  Location,
  MapInsets,
  MapMode,
  NodeId,
  NodeRef,
  RepoInfo,
  Snapshot,
  Theme,
} from "./bindings.ts";
export { ApiFailure } from "./backend.ts";

export interface Api {
  getSnapshot(): Promise<Snapshot>;
  /**
   * Resolves with the snapshot, then calls `onEnvelope` for each later event,
   * in rising `seq`. Envelopes already in the snapshot are dropped; a gap is
   * reported once to the console.
   */
  subscribe(onEnvelope: (envelope: Envelope) => void): Promise<Snapshot>;
  /**
   * State commands (#124). Each resolves once Rust changed its state; the
   * store changes when the event comes back. Components never write the
   * store themselves.
   */
  select(id: NodeId): Promise<void>;
  clearSelection(): Promise<void>;
  setLens(lens: LensId): Promise<void>;
  setMode(mode: MapMode): Promise<void>;
  setTheme(theme: Theme): Promise<void>;
  /** How much of the window the panels cover, in CSS pixels (#127). */
  setMapInsets(insets: MapInsets): Promise<void>;
  /**
   * Repository commands (#125): open a folder (refused for anything else
   * or while one is open) and index it again. Progress arrives as
   * `repoChanged` and `indexChanged` events.
   */
  openRepository(path: string): Promise<void>;
  rebuildIndex(): Promise<void>;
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
    select: async (id) => (await backend).select(id),
    clearSelection: async () => (await backend).clearSelection(),
    setLens: async (lens) => (await backend).setLens(lens),
    setMode: async (mode) => (await backend).setMode(mode),
    setTheme: async (theme) => (await backend).setTheme(theme),
    setMapInsets: async (insets) => (await backend).setMapInsets(insets),
    openRepository: async (path) => (await backend).openRepository(path),
    rebuildIndex: async () => (await backend).rebuildIndex(),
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
  select: async (id) => (await backend()).select(id),
  clearSelection: async () => (await backend()).clearSelection(),
  setLens: async (lens) => (await backend()).setLens(lens),
  setMode: async (mode) => (await backend()).setMode(mode),
  setTheme: async (theme) => (await backend()).setTheme(theme),
  setMapInsets: async (insets) => (await backend()).setMapInsets(insets),
  openRepository: async (path) => (await backend()).openRepository(path),
  rebuildIndex: async () => (await backend()).rebuildIndex(),
});
