// What the interface can ask of Rust. One method per generated command
// (bindings.ts); the Tauri backend (tauri.ts) and the mock (mock/index.ts)
// both implement it. Components never use a backend directly: they use `api`
// from client.ts.
//
// Kept free of enums and parameter properties so Node's test runner can load
// it (type stripping only).

import type { ApiError, Envelope, LensId, MapInsets, MapMode, NodeId, Snapshot, Theme } from "./bindings.ts";

/** A command that came back with an `ApiError`. */
export class ApiFailure extends Error {
  readonly error: ApiError;
  constructor(error: ApiError) {
    super(`${error.code}: ${error.message}`);
    this.name = "ApiFailure";
    this.error = error;
  }
}

export interface ApiBackend {
  /** The current state, with the `seq` of the last event it reflects. */
  getSnapshot(): Promise<Snapshot>;
  /**
   * Opens the event stream and resolves with the snapshot it starts from.
   * `onEnvelope` may be called before this resolves, and may be called with
   * envelopes at or below the snapshot's `seq`: `api` (client.ts) filters
   * them. Rejects with `ApiFailure`.
   */
  subscribe(onEnvelope: (envelope: Envelope) => void): Promise<Snapshot>;
  // State commands (#124). Each resolves once Rust changed its state; the
  // change itself arrives as an event, never as the reply.
  select(id: NodeId): Promise<void>;
  clearSelection(): Promise<void>;
  setLens(lens: LensId): Promise<void>;
  setMode(mode: MapMode): Promise<void>;
  setTheme(theme: Theme): Promise<void>;
  setMapInsets(insets: MapInsets): Promise<void>;
  // Repository commands (#125). Progress arrives as `repoChanged` and
  // `indexChanged` events.
  /** Opens a folder; `refused` for anything else or while one is open. */
  openRepository(path: string): Promise<void>;
  /** Indexes the open repository again; `noRepository` when none is. */
  rebuildIndex(): Promise<void>;
}

/** Unwraps a generated command result: data, or throws `ApiFailure`. */
export function unwrap<T>(
  result: { status: "ok"; data: T } | { status: "error"; error: ApiError },
): T {
  if (result.status === "ok") return result.data;
  throw new ApiFailure(result.error);
}
