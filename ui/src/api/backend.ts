// What the interface can ask of Rust. One method per generated command
// (bindings.ts); the Tauri backend (tauri.ts) and the mock (mock/index.ts)
// both implement it. Components never use a backend directly: they use `api`
// from client.ts.
//
// Kept free of enums and parameter properties so Node's test runner can load
// it (type stripping only).

import type {
  ApiError,
  Envelope,
  LensId,
  MapMode,
  NavTarget,
  NodeId,
  Snapshot,
  Theme,
  ZoomLevel,
} from "./bindings.ts";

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
  // Repository commands (#125). Progress arrives as `repoChanged` and
  // `indexChanged` events.
  /** Opens a folder; `refused` for anything else or while one is open. */
  openRepository(path: string): Promise<void>;
  /** Indexes the open repository again; `noRepository` when none is. */
  rebuildIndex(): Promise<void>;
  // Navigation (#129). Each resolves once the move started; the camera
  // flies and the change arrives as `cameraChanged` and `locationChanged`.
  /** Flies to a node; `notFound` for an unknown one. */
  flyTo(target: NavTarget): Promise<void>;
  /** Flies to the framing of a zoom level around the centre of the view. */
  jumpToLevel(level: ZoomLevel): Promise<void>;
  /** Up one zoom level; nothing at the top. */
  goUp(): Promise<void>;
  /** Zooms into a node: one level deeper; a symbol to its file at Code. */
  zoomInto(node: NodeId): Promise<void>;
  /** Frames everything. */
  fitAll(): Promise<void>;
  /** Turns to `heading`, radians clockwise from north, in one flight. */
  setHeading(heading: number): Promise<void>;
  /** Moves the centre of the view to a ground point at once. */
  panTo(centre: [number, number]): Promise<void>;
  /** Back and forward through the places visited; nothing at either end. */
  historyBack(): Promise<void>;
  historyForward(): Promise<void>;
}

/** Unwraps a generated command result: data, or throws `ApiFailure`. */
export function unwrap<T>(
  result: { status: "ok"; data: T } | { status: "error"; error: ApiError },
): T {
  if (result.status === "ok") return result.data;
  throw new ApiFailure(result.error);
}
