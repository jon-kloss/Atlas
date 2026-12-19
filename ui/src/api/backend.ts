// What the interface can ask of Rust. One method per generated command
// (bindings.ts); the Tauri backend (tauri.ts) and the mock (mock/index.ts)
// both implement it. Components never use a backend directly: they use `api`
// from client.ts.
//
// Kept free of enums and parameter properties so Node's test runner can load
// it (type stripping only).

import type {
  ApiError,
  CustomLensLoaded,
  EditorOptions,
  Envelope,
  ExportFormat,
  ExportOutcome,
  ExportTable,
  NameAnswer,
  TextAnswer,
  TopicAnswer,
  FileMeta,
  HistoryInfo,
  LensId,
  LensInfo,
  MapInsets,
  MapMode,
  NavTarget,
  NodeId,
  RecentEntry,
  Overview,
  SaveOutcome,
  Snapshot,
  Theme,
  TimeWindow,
  ZoomLevel,
} from "./bindings.ts";
import type { FileFrame, NodeListFrame, RectsFrame, SpansFrame } from "./frame.ts";
import type { LinksApi } from "./links.ts";
import type { BriefingApi } from "./briefing.ts";
import type { IntrosApi } from "./intros.ts";

/** What `setDockedSizes` asks for (#128): one side or both. */
export interface DockedSizeRequest {
  left?: number;
  right?: number;
}

/** A command that came back with an `ApiError`. */
export class ApiFailure extends Error {
  readonly error: ApiError;
  constructor(error: ApiError) {
    super(`${error.code}: ${error.message}`);
    this.name = "ApiFailure";
    this.error = error;
  }
}

export interface ApiBackend extends LinksApi, BriefingApi, IntrosApi {
  /** The current state, with the `seq` of the last event it reflects. */
  getSnapshot(): Promise<Snapshot>;
  editorOptions(): Promise<EditorOptions>;
  setEditor(id: string, args: string[], browse: boolean): Promise<boolean>;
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
  previewNode(node: NodeId | null, restore: boolean): Promise<void>;
  setLens(lens: LensId): Promise<void>;
  /** The time window of the windowed Git lenses (#558). */
  setTimeWindow(window: TimeWindow): Promise<void>;
  /** Loads a CSV or JSON lens file as the Custom lens and shows it (#561). */
  loadCustomLens(path: string): Promise<CustomLensLoaded>;
  /** The lenses with what colour and height mean and the real scale (#135). */
  listLenses(): Promise<LensInfo[]>;
  setMode(mode: MapMode): Promise<void>;
  setTheme(theme: Theme): Promise<void>;
  setReducedMotion(on: boolean): Promise<void>;
  setMapInsets(insets: MapInsets): Promise<void>;
  /** The docked columns' widths (#128); a side left out keeps its width. */
  setDockedSizes(sizes: DockedSizeRequest): Promise<void>;
  // Repository commands (#125). Progress arrives as `repoChanged` and
  // `indexChanged` events.
  /** Opens a folder; `refused` for anything else or while one is open. */
  openRepository(path: string): Promise<void>;
  /** Indexes the open repository again; `noRepository` when none is. */
  rebuildIndex(): Promise<void>;
  /**
   * Uses a SCIP index file for the open repository, or forgets it with
   * `null` (#457): remembered in the cache folder and indexed again.
   * `refused` for a path that is not a readable file.
   */
  useScipIndex(path: string | null): Promise<void>;
  // Recent repositories (#137). The page names an entry by `id`; no path
  // goes back to Rust.
  /** The list, newest first, at most 10. */
  listRecent(): Promise<RecentEntry[]>;
  /** Opens entry `id`; `notFound` for an unknown id, `refused` for a folder that is gone. */
  openRecent(id: number): Promise<void>;
  /** Takes entry `id` off the list; its index stays. `notFound` for an unknown id. */
  forgetRecent(id: number): Promise<void>;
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
  /** The city's outline for the minimap (#134); `noRepository` until laid out. */
  getMinimap(): Promise<RectsFrame>;
  // The highlight set (#348). What is lit arrives as `highlightChanged`.
  /**
   * Lights the files (and symbols' files) `nodes` names, under `label`;
   * `noRepository` when none is open. `tiers`, one per node, lights them by
   * strength: 0 brightest, each higher tier dimmer (#449).
   */
  setHighlight(label: string, nodes: NodeId[], tiers?: number[] | null): Promise<void>;
  /** Lights nothing any more. */
  clearHighlight(): Promise<void>;
  /** Whether the focus (#536) lights and draws Possible connections too; arrives as `focusLinksChanged`. */
  setFocusPossible(include: boolean): Promise<void>;
  /** The lit buildings for the minimap, in its coordinates; `notFound` while nothing is lit. */
  getHighlightMarks(): Promise<RectsFrame>;
  // File commands (#142), for the code panel. Files are named by node id,
  // never by path.
  /**
   * What Atlas knows about a file or symbol, for the inspector (#138);
   * `notFound` for any other node.
   */
  getOverview(node: NodeId): Promise<Overview>;
  /** The History tab's data (#503); `notFound` for a node with no history to show. */
  getHistory(node: NodeId): Promise<HistoryInfo>;
  /**
   * Opens a file or symbol in the editor (#146); `line` and `column` are the
   * code panel's cursor, 1-based. Rejects with `ApiFailure`: `notFound`,
   * `noRepository`, or `refused` with a message fit for the status area.
   */
  openInEditor(node: NodeId, line: number | null, column: number | null): Promise<void>;
  /**
   * Every symbol of a file in source order, as a node list: `flags` holds
   * the depth (low four bits) and the kind (high four), `value` the start
   * line (#138).
   */
  listSymbols(file: NodeId): Promise<NodeListFrame>;
  /** The overview with nothing selected: the repository's Shape facts (#139). */
  getRepoOverview(): Promise<Overview>;
  /**
   * The files below a module, district or region ranked for `lens`, as a
   * node list: `name` is the path, `value` the lens value, most first, ties by
   * path; `meta.total` counts all of its files (#139).
   */
  listRankedFiles(container: NodeId | null, lens: LensId, blockMap?: boolean): Promise<NodeListFrame>;
  /** Calibrated lens height and sRGB label for each requested block. */
  getBlockMetrics(ids: NodeId[], lens: LensId, theme: Theme): Promise<NodeListFrame>;
  /**
   * Search (#424). Names answer on every keystroke; text and topics after a
   * 150 ms pause. A newer request of a kind makes the older one resolve with
   * `cancelled` set. Rejects with `noRepository` or `notFound` (not ready).
   */
  searchNames(query: string, limit: number): Promise<NameAnswer>;
  searchText(query: string, limit: number): Promise<TextAnswer>;
  searchTopic(query: string, limit: number): Promise<TopicAnswer>;
  /**
   * Writes a list the page shows as CSV or JSON to a path the user picks in a
   * save dialog (#475, SDD 15.3); `null` when the user cancels. Paths in the
   * table are relative to the repository root. Rejects with `ApiFailure`.
   */
  exportList(table: ExportTable, format: ExportFormat): Promise<ExportOutcome | null>;
  /** The files that parsed with errors, as a node list (#136). */
  listParseProblems(): Promise<NodeListFrame>;
  /** The file's metadata and editor text (`null` for binary or huge files). */
  readFile(node: NodeId): Promise<FileFrame>;
  /** As `readFile`, and changes on disk arrive as `fileChangedOnDisk`. */
  openFile(node: NodeId): Promise<FileFrame>;
  /** Highlight spans of the file, read from disk by Rust (#140). */
  highlightFile(node: NodeId): Promise<SpansFrame>;
  /** Stops watching the file. */
  closeFile(node: NodeId): Promise<void>;
  /** The file's metadata, without its text. */
  statFile(node: NodeId): Promise<FileMeta>;
  /**
   * Saves the editor text if the file on disk still hashes to
   * `expectedHash` (`null`: the file was deleted and is saved again).
   */
  saveFile(node: NodeId, expectedHash: string | null, text: string): Promise<SaveOutcome>;
  /** Highlight spans of `text`, exactly what the editor holds, in the file's language (#144). */
  highlightText(node: NodeId, text: string): Promise<SpansFrame>;
  // The code panel's unsaved edits (#144).
  /** Marks the file as having unsaved edits, or not; `unsavedChanged` follows. */
  setUnsaved(node: NodeId, unsaved: boolean): Promise<void>;
  /**
   * The answer to `closeRequested`: the window closes when `discard` is set
   * or nothing is unsaved any more; `refused` otherwise.
   */
  confirmClose(discard: boolean): Promise<void>;
  /**
   * Asks every webview's inspector to open the code panel on the file at a
   * line (#528); `codeRequested` follows with a new `seq`. `notFound` for an
   * unknown node, a node that is no file or symbol, or a line past the end
   * of the file; `refused` for line 0.
   */
  showCode(node: NodeId, line: number): Promise<void>;
}

/** Unwraps a generated command result: data, or throws `ApiFailure`. */
export function unwrap<T>(
  result: { status: "ok"; data: T } | { status: "error"; error: ApiError },
): T {
  if (result.status === "ok") return result.data;
  throw new ApiFailure(result.error);
}
