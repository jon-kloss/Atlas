// The only module components import to reach Rust. `api` uses the Tauri
// backend inside the shell and the mock elsewhere; the choice is made once,
// on first use. The mock is loaded with a dynamic import, so it is its own
// chunk and never loads inside the shell.

import type {
  CustomLensLoaded,
  EditorOptions,
  Envelope,
  FileMeta,
  HistoryInfo,
  ExportFormat,
  ExportOutcome,
  ExportTable,
  NameAnswer,
  TextAnswer,
  TopicAnswer,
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
import type { ApiBackend, DockedSizeRequest } from "./backend.ts";
import { linksVia, type LinksApi } from "./links.ts";
import { briefingVia, type BriefingApi } from "./briefing.ts";
import { introsVia, type IntrosApi } from "./intros.ts";
import { chooseBackend } from "./choose.ts";
import { createEnvelopeFilter } from "./subscription.ts";
import { inShell } from "../shell.ts";

export type { DockedSizeRequest } from "./backend.ts";
export type {
  AuthorBasis,
  HistoryAuthor,
  HistoryFile,
  HistoryInfo,
  HistoryScope,
  ApiError,
  Badge,
  HitLine,
  MatchTier,
  NameAnswer,
  NameField,
  NameHit,
  Strength,
  StrengthCounts,
  TextAnswer,
  TextColumn,
  TextHit,
  TopicAnswer,
  TopicHit,
  TopicReason,
  ApiEvent,
  Briefing,
  BriefingRow,
  BriefingRowKind,
  FirstOpen,
  Handoff,
  StopKind,
  TourProgress,
  TourStop,
  CameraSummary,
  ChangedFiles,
  CodeRequest,
  DiskChange,
  DockedSizes,
  DropNotice,
  DropState,
  Encoding,
  Envelope,
  ErrorCode,
  FileKind,
  FileMeta,
  FileOverview,
  FocusLinks,
  FocusLit,
  Highlight,
  IndexError,
  IndexState,
  KindCount,
  LanguageShare,
  LensHistory,
  LensId,
  LensInfo,
  LensScale,
  LegendClass,
  LegendEntry,
  LensValue,
  LineEnding,
  GitState,
  History,
  HistoryPhase,
  Links,
  LinksPhase,
  LiveUpdates,
  Location,
  MapInsets,
  MapMode,
  ModuleOverview,
  NavTarget,
  NodeId,
  NodeRef,
  Overview,
  ReadOnlyReason,
  RecentEntry,
  RegionOverview,
  RepoInfo,
  RepoOverview,
  SaveOutcome,
  Snapshot,
  SymbolOverview,
  SymbolRow,
  Theme,
  TimeWindow,
  UnitOverview,
  ZoomLevel,
} from "./bindings.ts";
export type { FileFrame, NodeListFrame, NodeRow, RectsFrame, SpansFrame } from "./frame.ts";
export { ApiFailure } from "./backend.ts";

export interface Api extends LinksApi, BriefingApi, IntrosApi {
  getSnapshot(): Promise<Snapshot>;
  editorOptions(): Promise<EditorOptions>;
  setEditor(id: string, args: string[], browse: boolean): Promise<boolean>;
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
  /**
   * The search box's preview (#466): `node` gets the hover highlight and,
   * when off screen, the camera flies to it (not a place in the history);
   * `null` ends the preview: with `restore` (Esc) the camera flies back to
   * where it was before the preview moved it; without (Enter) it stays.
   * Never changes the selection. The change arrives as `hoverChanged`.
   */
  previewNode(node: NodeId | null, restore: boolean): Promise<void>;
  setLens(lens: LensId): Promise<void>;
  /**
   * The time window of the windowed Git lenses (#558, SDD 9): Churn counts
   * the commits inside it. Lenses with `history: "window"` use it. The
   * change arrives as `timeWindowChanged`.
   */
  setTimeWindow(window: TimeWindow): Promise<void>;
  /**
   * Loads a CSV or JSON lens file as the values of the Custom lens and shows
   * that lens (#561). Rejects with `refused` and a plain message (with the
   * line) for a file that cannot be used.
   */
  loadCustomLens(path: string): Promise<CustomLensLoaded>;
  /** The lenses, with what colour and height mean and the real scale (#135). */
  listLenses(): Promise<LensInfo[]>;
  setMode(mode: MapMode): Promise<void>;
  setTheme(theme: Theme): Promise<void>;
  setReducedMotion(on: boolean): Promise<void>;
  /** How much of the window the panels cover, in CSS pixels (#127). */
  setMapInsets(insets: MapInsets): Promise<void>;
  /**
   * The docked layout's column widths in CSS pixels (#128): `left` for the
   * rail column, `right` for the inspector (0 collapses it). A side left out
   * keeps its width; Rust clamps both and refuses in overlay layout.
   */
  setDockedSizes(sizes: DockedSizeRequest): Promise<void>;
  /**
   * Repository commands (#125): open a folder (refused for anything else
   * or while one is open) and index it again. Progress arrives as
   * `repoChanged` and `indexChanged` events.
   */
  openRepository(path: string): Promise<void>;
  rebuildIndex(): Promise<void>;
  /**
   * Uses a SCIP index file for the open repository, or forgets it with
   * `null` (#457). What it gave arrives as `links.scip`.
   */
  useScipIndex(path: string | null): Promise<void>;
  /**
   * The recent repositories (#137): list them, open one or forget one by
   * `id`. No path goes back to Rust.
   */
  listRecent(): Promise<RecentEntry[]>;
  openRecent(id: number): Promise<void>;
  forgetRecent(id: number): Promise<void>;
  /**
   * Navigation (#129): the breadcrumb, zoom ladder, minimap and keys call
   * these. Each resolves once the move started; the store follows the
   * `cameraChanged` and `locationChanged` events.
   */
  flyTo(target: NavTarget): Promise<void>;
  jumpToLevel(level: ZoomLevel): Promise<void>;
  goUp(): Promise<void>;
  zoomInto(node: NodeId): Promise<void>;
  fitAll(): Promise<void>;
  setHeading(heading: number): Promise<void>;
  panTo(centre: [number, number]): Promise<void>;
  historyBack(): Promise<void>;
  historyForward(): Promise<void>;
  /**
   * The city's outline for the minimap (#134), as typed arrays. Fetch again
   * when `layoutGeneration` moves; `noRepository` until a layout exists.
   */
  getMinimap(): Promise<RectsFrame>;
  /**
   * The highlight set (#348): `setHighlight` lights the files (and the files
   * of the symbols) `nodes` names under `label` and dims everything else;
   * `clearHighlight` lights nothing any more. `tiers` (one per node, #449)
   * lights them by strength: 0 brightest, each higher tier dimmer. What is lit arrives as
   * `highlightChanged`. `getHighlightMarks` answers the lit buildings in the
   * minimap's coordinates (`notFound` while nothing is lit); fetch again
   * when `highlight.generation` moves.
   */
  setHighlight(label: string, nodes: NodeId[], tiers?: number[] | null): Promise<void>;
  clearHighlight(): Promise<void>;
  getHighlightMarks(): Promise<RectsFrame>;
  /**
   * The focus (#536): selecting anything lights what it uses and what uses
   * it. Whether Possible connections count too (off by default, SDD 6.2);
   * the change arrives as `focusLinksChanged`.
   */
  setFocusPossible(include: boolean): Promise<void>;
  /**
   * File commands (#142) for the code panel. `openFile` also asks Rust to
   * watch the file: a change on disk not made by Atlas arrives as
   * `fileChangedOnDisk` until `closeFile`. `saveFile` writes nothing and
   * answers `conflict` when the file on disk is not the one last read.
   */
  /**
   * The files that parsed with errors (#136): one row each, `name` the
   * repository path, `flags` bit 0 syntax errors; `meta.total` is the true
   * count. Binary, never JSON: the list can be long.
   */
  listParseProblems(): Promise<NodeListFrame>;
  /** The inspector's overview of a file or symbol (#138). */
  getOverview(node: NodeId): Promise<Overview>;
  /**
   * The History tab's data (#503): commits, first commit, last change,
   * authors by lines (names only) and the files that change together with a
   * file; totals for a module, unit or region. `notFound` for any other node
   * or while the index is not ready.
   */
  getHistory(node: NodeId): Promise<HistoryInfo>;
  /**
   * Opens a file or symbol in VS Code (or the editor `--editor` names) at
   * its line, or at the code panel's cursor (#146). Resolves once the
   * launch was handed to the system.
   */
  openInEditor(node: NodeId, line: number | null, column: number | null): Promise<void>;
  /** All symbols of a file as a node list (#138); see `symbolRowsOf`. */
  listSymbols(file: NodeId): Promise<NodeListFrame>;
  /** The overview with nothing selected: the repository's Shape facts (#139). */
  getRepoOverview(): Promise<Overview>;
  /** The files below a container ranked for `lens` (#139); see `rankedRowsOf`. */
  listRankedFiles(container: NodeId | null, lens: LensId, blockMap?: boolean): Promise<NodeListFrame>;
  /** Calibrated lens height and sRGB label for each requested block. */
  getBlockMetrics(ids: NodeId[], lens: LensId, theme: Theme): Promise<NodeListFrame>;
  /**
   * Search (#424): names on every keystroke; text and topics after a 150 ms
   * pause. A newer request of a kind answers instead of the older one, which
   * resolves with `cancelled` set: drop it. Names, paths, lines and reasons
   * are repository text.
   */
  searchNames(query: string, limit: number): Promise<NameAnswer>;
  searchText(query: string, limit: number): Promise<TextAnswer>;
  searchTopic(query: string, limit: number): Promise<TopicAnswer>;
  /** Saves a list as CSV or JSON where the user picks (#475); `null` when cancelled. */
  exportList(table: ExportTable, format: ExportFormat): Promise<ExportOutcome | null>;
  readFile(node: NodeId): Promise<FileFrame>;
  openFile(node: NodeId): Promise<FileFrame>;
  /** Highlight spans for the file (#140); `meta.skipped` says why there are none. */
  highlightFile(node: NodeId): Promise<SpansFrame>;
  closeFile(node: NodeId): Promise<void>;
  statFile(node: NodeId): Promise<FileMeta>;
  saveFile(node: NodeId, expectedHash: string | null, text: string): Promise<SaveOutcome>;
  /** Highlight spans of the editor's text (#144); a newer request stops an older one. */
  highlightText(node: NodeId, text: string): Promise<SpansFrame>;
  /**
   * The code panel's unsaved edits (#144): `setUnsaved` tells Rust a file has
   * (or no longer has) unsaved edits; the list comes back as `unsavedChanged`.
   * `confirmClose` answers a `closeRequested` event.
   */
  setUnsaved(node: NodeId, unsaved: boolean): Promise<void>;
  confirmClose(discard: boolean): Promise<void>;
  /** Opens the code panel of every inspector on the file at a line (#528). */
  showCode(node: NodeId, line: number): Promise<void>;
}

async function load(): Promise<ApiBackend> {
  const choice = chooseBackend(inShell(), window.location.search);
  if (choice.kind === "tauri") {
    return (await import("./tauri.ts")).createTauriBackend();
  }
  const { createMockBackend, scenarios } = await import("./mock/index.ts");
  // The block walkthrough uses the search corpus with its directed edges.
  // Preserve the native layout's unlinked search-only fixture.
  if (choice.scenario === "search" && new URLSearchParams(window.location.search).has("blocks")) {
    const { search } = scenarios;
    return createMockBackend({
      ...search,
      snapshot: {
        ...search.snapshot,
        links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false },
      },
    });
  }
  return createMockBackend(choice.scenario);
}

/** Wraps a backend with the subscription contract. */
export function createApi(backend: Promise<ApiBackend> | ApiBackend): Api {
  return {
    ...linksVia(async () => backend),
    ...briefingVia(async () => backend),
    ...introsVia(async () => backend),
    editorOptions: async () => (await backend).editorOptions(),
    setEditor: async (id, args, browse) => (await backend).setEditor(id, args, browse),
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
    previewNode: async (node, restore) => (await backend).previewNode(node, restore),
    setLens: async (lens) => (await backend).setLens(lens),
    setTimeWindow: async (window) => (await backend).setTimeWindow(window),
    loadCustomLens: async (path) => (await backend).loadCustomLens(path),
    listLenses: async () => (await backend).listLenses(),
    setMode: async (mode) => (await backend).setMode(mode),
    setTheme: async (theme) => (await backend).setTheme(theme),
    setReducedMotion: async (on) => (await backend).setReducedMotion(on),
    setMapInsets: async (insets) => (await backend).setMapInsets(insets),
    setDockedSizes: async (sizes) => (await backend).setDockedSizes(sizes),
    openRepository: async (path) => (await backend).openRepository(path),
    rebuildIndex: async () => (await backend).rebuildIndex(),
    useScipIndex: async (path) => (await backend).useScipIndex(path),
    listRecent: async () => (await backend).listRecent(),
    openRecent: async (id) => (await backend).openRecent(id),
    forgetRecent: async (id) => (await backend).forgetRecent(id),
    listParseProblems: async () => (await backend).listParseProblems(),
    getOverview: async (node) => (await backend).getOverview(node),
    getHistory: async (node) => (await backend).getHistory(node),
    openInEditor: async (node, line, column) => (await backend).openInEditor(node, line, column),
    listSymbols: async (file) => (await backend).listSymbols(file),
    getRepoOverview: async () => (await backend).getRepoOverview(),
    listRankedFiles: async (...args) => (await backend).listRankedFiles(...args),
    getBlockMetrics: async (...args) => (await backend).getBlockMetrics(...args),
    searchNames: async (query, limit) => (await backend).searchNames(query, limit),
    searchText: async (query, limit) => (await backend).searchText(query, limit),
    searchTopic: async (query, limit) => (await backend).searchTopic(query, limit),
    exportList: async (table, format) => (await backend).exportList(table, format),
    flyTo: async (target) => (await backend).flyTo(target),
    jumpToLevel: async (level) => (await backend).jumpToLevel(level),
    goUp: async () => (await backend).goUp(),
    zoomInto: async (node) => (await backend).zoomInto(node),
    fitAll: async () => (await backend).fitAll(),
    setHeading: async (heading) => (await backend).setHeading(heading),
    panTo: async (centre) => (await backend).panTo(centre),
    historyBack: async () => (await backend).historyBack(),
    historyForward: async () => (await backend).historyForward(),
    getMinimap: async () => (await backend).getMinimap(),
    setHighlight: async (label, nodes, tiers) => (await backend).setHighlight(label, nodes, tiers),
    clearHighlight: async () => (await backend).clearHighlight(),
    setFocusPossible: async (include) => (await backend).setFocusPossible(include),
    getHighlightMarks: async () => (await backend).getHighlightMarks(),
    readFile: async (node) => (await backend).readFile(node),
    openFile: async (node) => (await backend).openFile(node),
    highlightFile: async (node) => (await backend).highlightFile(node),
    closeFile: async (node) => (await backend).closeFile(node),
    statFile: async (node) => (await backend).statFile(node),
    saveFile: async (node, hash, text) => (await backend).saveFile(node, hash, text),
    highlightText: async (node, text) => (await backend).highlightText(node, text),
    setUnsaved: async (node, unsaved) => (await backend).setUnsaved(node, unsaved),
    confirmClose: async (discard) => (await backend).confirmClose(discard),
    showCode: async (node, line) => (await backend).showCode(node, line),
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
  ...linksVia(backend),
  ...briefingVia(backend),
  ...introsVia(backend),
  getSnapshot: async () => (await backend()).getSnapshot(),
  editorOptions: async () => (await backend()).editorOptions(),
  setEditor: async (id, args, browse) => (await backend()).setEditor(id, args, browse),
  subscribe: async (cb) => (await backend()).subscribe(cb),
  select: async (id) => (await backend()).select(id),
  clearSelection: async () => (await backend()).clearSelection(),
  previewNode: async (node, restore) => (await backend()).previewNode(node, restore),
  setLens: async (lens) => (await backend()).setLens(lens),
  setTimeWindow: async (window) => (await backend()).setTimeWindow(window),
  loadCustomLens: async (path) => (await backend()).loadCustomLens(path),
  listLenses: async () => (await backend()).listLenses(),
  setMode: async (mode) => (await backend()).setMode(mode),
  setTheme: async (theme) => (await backend()).setTheme(theme),
  setReducedMotion: async (on) => (await backend()).setReducedMotion(on),
  setMapInsets: async (insets) => (await backend()).setMapInsets(insets),
  setDockedSizes: async (sizes) => (await backend()).setDockedSizes(sizes),
  openRepository: async (path) => (await backend()).openRepository(path),
  rebuildIndex: async () => (await backend()).rebuildIndex(),
  useScipIndex: async (path) => (await backend()).useScipIndex(path),
  listRecent: async () => (await backend()).listRecent(),
  openRecent: async (id) => (await backend()).openRecent(id),
  forgetRecent: async (id) => (await backend()).forgetRecent(id),
  listParseProblems: async () => (await backend()).listParseProblems(),
  getOverview: async (node) => (await backend()).getOverview(node),
  getHistory: async (node) => (await backend()).getHistory(node),
  openInEditor: async (node, line, column) => (await backend()).openInEditor(node, line, column),
  listSymbols: async (file) => (await backend()).listSymbols(file),
  getRepoOverview: async () => (await backend()).getRepoOverview(),
  listRankedFiles: async (...args) => (await backend()).listRankedFiles(...args),
  getBlockMetrics: async (...args) => (await backend()).getBlockMetrics(...args),
  searchNames: async (query, limit) => (await backend()).searchNames(query, limit),
  searchText: async (query, limit) => (await backend()).searchText(query, limit),
  searchTopic: async (query, limit) => (await backend()).searchTopic(query, limit),
  exportList: async (table, format) => (await backend()).exportList(table, format),
  flyTo: async (target) => (await backend()).flyTo(target),
  jumpToLevel: async (level) => (await backend()).jumpToLevel(level),
  goUp: async () => (await backend()).goUp(),
  zoomInto: async (node) => (await backend()).zoomInto(node),
  fitAll: async () => (await backend()).fitAll(),
  setHeading: async (heading) => (await backend()).setHeading(heading),
  panTo: async (centre) => (await backend()).panTo(centre),
  historyBack: async () => (await backend()).historyBack(),
  historyForward: async () => (await backend()).historyForward(),
  getMinimap: async () => (await backend()).getMinimap(),
  setHighlight: async (label, nodes, tiers) => (await backend()).setHighlight(label, nodes, tiers),
  clearHighlight: async () => (await backend()).clearHighlight(),
  setFocusPossible: async (include) => (await backend()).setFocusPossible(include),
  getHighlightMarks: async () => (await backend()).getHighlightMarks(),
  readFile: async (node) => (await backend()).readFile(node),
  openFile: async (node) => (await backend()).openFile(node),
  highlightFile: async (node) => (await backend()).highlightFile(node),
  closeFile: async (node) => (await backend()).closeFile(node),
  statFile: async (node) => (await backend()).statFile(node),
  saveFile: async (node, hash, text) => (await backend()).saveFile(node, hash, text),
  highlightText: async (node, text) => (await backend()).highlightText(node, text),
  setUnsaved: async (node, unsaved) => (await backend()).setUnsaved(node, unsaved),
  confirmClose: async (discard) => (await backend()).confirmClose(discard),
  showCode: async (node, line) => (await backend()).showCode(node, line),
});

/**
 * Tests in a plain browser only: the mock backend the page uses, for its
 * test helpers (`simulateDiskChange`, `simulateCloseRequest`). `null` inside
 * the shell.
 */
export async function mockBackendForTests(): Promise<unknown> {
  if (inShell()) return null;
  return backend();
}
