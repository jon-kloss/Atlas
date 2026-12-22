// The mock backend: answers the commands in memory from fixture.ts. Used in a
// plain browser (`?mock=<scenario>`) and in tests; never inside the shell.
//
// Like Rust, it keeps one state and one `seq` counter for every subscriber:
// a state command that changes a value sends one event to each, and a
// command that changes nothing sends none.

import type {
  ApiEvent,
  NodeId,
  CameraSummary,
  DropState,
  Envelope,
  Location,
  NodeRef,
  RecentEntry,
  ScipStatus,
  Snapshot,
  ZoomLevel,
  Overview,
} from "../bindings.ts";
import { ApiFailure, type ApiBackend } from "../backend.ts";
import { applyEvent } from "../../state/reduce.ts";
import { motionPreference } from "../../motion.ts";
import {
  INDEXING,
  SMALL_MODULE,
  SMALL_UNIT,
  SMALL_UNITS,
  mockLenses,
  problemNode,
  problemNodeOf,
  scenarios,
  type Scenario,
} from "./fixture.ts";
import { SYMBOL_KINDS } from "../../inspector/overview.ts";
import { mockBlockMetrics, mockContainerOverview, mockRankedFiles, mockRepoOverview } from "./containers.ts";
import { mockOverview, mockSymbols } from "./overview.ts";
import { createMockFiles, type MockFiles } from "./files.ts";
import { mockRects } from "./minimap.ts";
import { createMockHistory } from "./history.ts";
import { createMockLinks } from "./links.ts";
import { alignClassCounts, countsFromTools } from "./lensCounts.ts";
import { mockLight, mockMarks } from "./highlight.ts";
import { mockFocus } from "./focus.ts";
import { createMockBriefing } from "./briefing.ts";
import { createMockIntros } from "./intros.ts";
import { createMockSearch, searchFileText, searchSymbolOf } from "./search.ts";
import { createMockExport } from "./export.ts";

export { scenarios };

/** Test helpers for the close handshake (#144). */
export interface MockClose {
  /**
   * The window is asked to close, as the shell does: `true` when it closes
   * at once; with unsaved files it stays open and `closeRequested` is
   * published.
   */
  simulateCloseRequest(): boolean;
  /** How many times the window was closed after the page confirmed. */
  closedCount(): number;
}

/** The most files the unsaved list holds (Rust's `MAX_UNSAVED`). */
const MAX_UNSAVED = 20;

/** The five zoom levels, coarse to fine. */
const LEVELS: ZoomLevel[] = ["systems", "modules", "files", "symbols", "code"];
/** Half the width of the ground the fake camera sees at each level, cells. */
const SPAN = [400, 100, 30, 8, 3];
/** Most places the mock's history keeps each way, as Rust does. */
const HISTORY_CAP = 200;

/** A visited place in the mock's history. */
interface Place {
  location: Location;
  camera: CameraSummary;
  selection: Snapshot["selection"];
}

const refused = (message: string) => new ApiFailure({ code: "refused", message: `mock: ${message}` });

/** The fake camera looking down at `centre` at `level`. */
function cameraAt(centre: [number, number], level: ZoomLevel, heading: number): CameraSummary {
  const s = SPAN[LEVELS.indexOf(level)];
  const [x, y] = centre;
  return {
    centre: [x, y],
    heading,
    tilt: 0,
    frame: [
      [x - s, y - s],
      [x + s, y - s],
      [x + s, y + s],
      [x - s, y + s],
    ],
  };
}

/** The connections are found (or being updated), so the graph lenses have values. */
const connectedPhase = (phase: string): boolean => phase === "ready" || phase === "updating";

export function createMockBackend(
  name: string | Scenario = "small",
  /** How events are delivered; the default is a macrotask per envelope. */
  schedule: (run: () => void) => void = (run) => void setTimeout(run, 0),
): ApiBackend &
  Pick<MockFiles, "simulateDiskChange"> &
  MockClose & {
    /** What the native shell does on a drag or a refused drop (#137). */
    simulateDrop(update: Partial<DropState>): void;
  } {
  if (typeof name === "string" && !Object.hasOwn(scenarios, name)) {
    console.warn(`atlas mock: unknown scenario "${name}", using "small"`);
  }
  const scenario = typeof name === "string" ? (Object.hasOwn(scenarios, name) ? scenarios[name] : scenarios.small) : name;
  // The state is the scenario's snapshot with its script applied. Until a
  // command changes something, `subscribe` replays the scenario (snapshot,
  // then script) so the client's filtering is exercised; afterwards it
  // returns the current state.
  // As Rust starts with `--theme` (#126), the mock starts with the theme the
  // page was given on `window.__ATLAS_SHELL__`, if any.
  const shellTheme = (globalThis as { __ATLAS_SHELL__?: { theme?: unknown } }).__ATLAS_SHELL__?.theme;
  const units = scenario.units ?? 3;
  // The highlight set (#348): the lit files, and the generation the next
  // request takes. A scenario may start with one lit.
  let litFiles: NodeId[] = [];
  let highlightGeneration = 0;
  const lightUp = (label: string, nodes: readonly NodeId[]) => {
    highlightGeneration += 1;
    const lit = mockLight(label, nodes, scenario.nodes, units, highlightGeneration);
    litFiles = lit.files;
    return lit.highlight;
  };
  const initial = scenario.highlight ? lightUp(scenario.highlight.label, scenario.highlight.nodes) : null;
  const start: Snapshot = {
    ...scenario.snapshot,
    // Seed the page preference without advancing the scripted event sequence.
    ...(typeof window !== "undefined" ? { reducedMotion: motionPreference().matches } : {}),
    ...(shellTheme === "night" || shellTheme === "blueprint" ? { theme: shellTheme } : {}),
    ...(initial ? { highlight: initial } : {}),
  };
  let state: Snapshot = scenario.script.reduce(applyEvent, start);
  let customValues: readonly number[] | undefined;
  const scriptEnd = Math.max(start.seq, ...scenario.script.map((e) => e.seq));
  let seq = scriptEnd;
  // One backend can serve several stores (webviews); it has no webview
  // labels, so unlike Rust it cannot replace a reloaded webview's stream.
  const subscribers = new Set<(envelope: Envelope) => void>();
  // The mock's view history (#129).
  const back: Place[] = [];
  const forward: Place[] = [];

  const current = (): Snapshot => state;

  const publish = (event: ApiEvent) => {
    seq += 1;
    const envelope: Envelope = { seq, event };
    state = applyEvent(current(), envelope);
    for (const deliver of subscribers) schedule(() => deliver(structuredClone(envelope)));
  };

  /** Publishes `event` when `field` would change. */
  const change = async <K extends keyof Snapshot>(field: K, value: Snapshot[K], event: ApiEvent) => {
    if (JSON.stringify(current()[field]) !== JSON.stringify(value)) publish(event);
  };

  // The mock's recent list (#137): newest first, at most 10, as Rust keeps it.
  const recent: RecentEntry[] = structuredClone(scenario.recent ?? []);
  const touchRecent = (path: string) => {
    const name = path.split(/[\\/]/).filter((p) => p !== "").pop() ?? "repository";
    const i = recent.findIndex((r) => r.displayPath === path);
    const entry = i >= 0 ? recent.splice(i, 1)[0] : { id: Math.max(0, ...recent.map((r) => r.id)) + 1, name, displayPath: path, exists: true };
    recent.unshift(entry);
    recent.length = Math.min(recent.length, 10);
  };
  // The close handshake (#144), as crates/atlas-app/src/session/close.rs.
  let closePending = false;
  let closeConfirmed = false;
  let closed = 0;

  // The focus (#536) and the page's own set are kept apart, as in Rust
  // (crates/atlas-app/src/repo/focus.rs): the one set last is lit, and
  // clearing one never clears the other.
  let page: { label: string; nodes: NodeId[] } | null = scenario.highlight
    ? { label: scenario.highlight.label, nodes: [...scenario.highlight.nodes] }
    : null;
  let orders = 0;
  let pageOrder = 0;
  let focusOrder = 0;
  const relight = (newPage = false) => {
    const s = current();
    const ready = s.links.phase === "ready" || s.links.phase === "updating";
    const focus =
      ready && s.selection
        ? mockFocus(scenario.nodes, s.selection.id, s.focusLinks.includePossible, scenario.manyImports === true)
        : null;
    const focusWins = focus != null && (page == null || focusOrder > pageOrder);
    const lit = focusWins ? focus.lit : null;
    if (JSON.stringify(s.focusLinks.lit) !== JSON.stringify(lit)) {
      publish({ type: "focusLinksChanged", focusLinks: { ...s.focusLinks, lit } });
    }
    if (focusWins) {
      const label = s.selection?.name ?? "";
      const same = s.highlight != null && s.highlight.label === label && JSON.stringify(litFiles) === JSON.stringify(focus.files);
      if (!same) publish({ type: "highlightChanged", highlight: lightUp(label, focus.files) });
    } else if (page != null) {
      if (newPage || s.highlight == null || s.highlight.label !== page.label) {
        publish({ type: "highlightChanged", highlight: lightUp(page.label, page.nodes) });
      }
    } else {
      litFiles = [];
      // As Rust: no event when nothing was lit.
      if (s.highlight != null) publish({ type: "highlightChanged", highlight: null });
    }
  };

  const files = createMockFiles(
    () => scenario.nodes,
    () => current().repo != null,
    (event) => publish(event),
    (n) => searchFileText(scenario.nodes, n, scenario.search),
  );

  const links = createMockLinks(() => scenario.nodes, () => current().repo != null, () => scenario.manyImports === true, () => {
    const s = current().links.scip;
    return s?.phase === "used" ? s.used : 0;
  });

  return {
    ...links,
    ...createMockHistory(() => scenario.nodes, () => current().repo != null, () => current().history.phase),
    ...createMockIntros(),
    ...createMockBriefing(() => scenario.briefing, scenario.firstOpen, () => current().repo != null),
    async getMinimap() {
      requireRepo();
      return mockRects(units, current().layoutGeneration);
    },
    async setHighlight(label, nodes, tiers) {
      requireRepo();
      // The mock draws no map: tiers only have to be one per node, as Rust asks.
      if (tiers != null && tiers.length !== nodes.length) {
        throw new ApiFailure({ code: "refused", message: "mock: one tier per node" });
      }
      page = { label, nodes: [...nodes] };
      pageOrder = ++orders;
      // One highlightChanged per call, as Rust.
      relight(true);
    },
    async clearHighlight() {
      page = null;
      pageOrder = ++orders;
      relight();
    },
    async setFocusPossible(include) {
      const now = current().focusLinks;
      if (now.includePossible === include) return;
      publish({ type: "focusLinksChanged", focusLinks: { ...now, includePossible: include } });
      relight();
    },
    async getHighlightMarks() {
      const highlight = current().highlight;
      if (highlight == null) throw new ApiFailure({ code: "notFound", message: "mock: nothing is lit" });
      return mockMarks(litFiles, scenario.nodes, units, highlight.generation);
    },
    async listParseProblems() {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const count = scenario.problems ?? 0;
      const rows = Array.from({ length: count }, (_, i) => {
        const n = problemNode(i);
        return { id: n.id, kind: n.kind, flags: 1, value: 0, name: n.path ?? n.name };
      });
      return { meta: { total: count, valueUnit: "" }, rows };
    },
    async getOverview(node) {
      const connected = () => connectedPhase(current().links.phase);
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const known = scenario.nodes.find((n) => n.id === node);
      // A symbol a search hit names (#521): selected, it opens its file's code at its line.
      const sym = known ? undefined : searchSymbolOf(scenario.nodes, node, scenario.search?.generatedSymbols);
      const o: Overview | undefined = known
        ? mockContainerOverview(scenario.nodes, known) ?? mockOverview(known, connected())
        : (mockOverview(problemNodeOf(node), connected()) ??
          (sym && {
            kind: "symbol",
            node: sym.symbol,
            subkind: "function",
            signature: null,
            file: sym.file,
            parent: null,
            startLine: sym.line,
            endLine: sym.line,
          }));
      if (!o) throw new ApiFailure({ code: "notFound", message: `mock: no overview for ${node}` });
      return structuredClone(o);
    },
    async getRepoOverview() {
      const repo = current().repo;
      if (repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      // The error fixture failed on first open, before any graph was ready.
      if (scenario.firstOpenFailed && current().index.phase === "error") {
        throw new ApiFailure({ code: "notFound", message: "mock: no index is ready" });
      }
      return structuredClone(mockRepoOverview(scenario.nodes, repo.name, scenario.units ?? 3));
    },
    async getBlockMetrics(ids, lens, theme, facts) {
      const state = current();
      if (state.repo == null) throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      return mockBlockMetrics(scenario.nodes, ids, lens, theme, state.timeWindow,
        connectedPhase(state.links.phase), links, scenario.manyImports, facts ? state : undefined, customValues);
    },
    async listRankedFiles(container, lens, blockMap) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      if (container == null) return mockRankedFiles(scenario.nodes, null, lens, blockMap);
      const node = scenario.nodes.find((n) => n.id === container);
      if (!node || !["module", "unit", "region"].includes(node.kind)) {
        throw new ApiFailure({ code: "notFound", message: `mock: no container ${container}` });
      }
      return mockRankedFiles(scenario.nodes, node, lens);
    },
    async openInEditor(node, line, column) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const known = scenario.nodes.find((n) => n.id === node) ?? problemNodeOf(node);
      if (!known || (known.kind !== "file" && known.kind !== "symbol")) {
        throw new ApiFailure({ code: "notFound", message: `mock: nothing to open for ${node}` });
      }
      // What a test reads back, and a switch that makes the launch fail.
      const g = globalThis as { __atlasEditorCalls?: unknown[]; __atlasEditorFails?: boolean };
      (g.__atlasEditorCalls ??= []).push({ node, line, column });
      if (g.__atlasEditorFails) {
        throw new ApiFailure({ code: "refused", message: "Could not open VS Code. Is it installed?" });
      }
    },
    async listSymbols(file) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const rows = mockSymbols(file);
      if (!rows) throw new ApiFailure({ code: "notFound", message: `mock: no file ${file}` });
      return {
        meta: { total: rows.length, valueUnit: "line" },
        rows: rows.map((r) => ({
          id: r.id,
          kind: "symbol" as const,
          flags: Math.min(r.depth, 15) | ((SYMBOL_KINDS as readonly string[]).indexOf(r.subkind) << 4),
          value: r.startLine,
          name: r.name,
        })),
      };
    },
    readFile: files.readFile,
    openFile: files.openFile,
    highlightFile: files.highlightFile,
    closeFile: files.closeFile,
    statFile: files.statFile,
    saveFile: files.saveFile,
    simulateDiskChange: files.simulateDiskChange,
    highlightText: files.highlightText,
    ...createMockSearch(
      () => scenario.nodes,
      () => current().repo != null,
      undefined,
      () => current().index.phase !== "indexing",
      scenario.search,
    ),
    ...createMockExport(),
    async setUnsaved(node, unsaved) {
      // As Rust: clearing always works.
      if (unsaved) requireRepo();
      if (unsaved && scenario.nodes.some((n) => n.id === node && n.kind !== "file")) {
        throw new ApiFailure({ code: "notFound", message: `mock: no file ${node}` });
      }
      const now = current().unsaved;
      const has = now.includes(node);
      if (has === unsaved) return;
      if (unsaved && now.length >= MAX_UNSAVED) throw refused("too many unsaved files");
      const list = unsaved ? [...now, node].sort() : now.filter((n) => n !== node);
      publish({ type: "unsavedChanged", unsaved: list });
    },
    async showCode(node, line) {
      // As Rust: a file, or a symbol's file; a line from 1 to the file's end.
      requireRepo();
      if (!Number.isInteger(line) || line < 1) throw refused("lines count from 1");
      const sym = searchSymbolOf(scenario.nodes, node);
      const file = sym ? sym.file : scenario.nodes.find((n) => n.id === node && n.kind === "file");
      if (!file) throw new ApiFailure({ code: "notFound", message: `mock: no file or symbol ${node}` });
      if (!sym) {
        const meta = await files.statFile(node);
        if (line > Math.max(meta.lines, 1)) {
          throw new ApiFailure({ code: "notFound", message: "mock: the line is past the end of the file" });
        }
      }
      const seq = (current().codeRequest?.seq ?? 0) + 1;
      publish({ type: "codeRequested", codeRequest: { node, file, line, seq } });
    },
    async confirmClose(discard) {
      if (!closePending) throw refused("no close of the window is waiting");
      if (!discard && current().unsaved.length > 0) throw refused("files still have unsaved edits");
      closePending = false;
      closeConfirmed = true;
      closed += 1;
    },
    simulateCloseRequest() {
      if (closeConfirmed || current().unsaved.length === 0) return true;
      closePending = true;
      publish({ type: "closeRequested", closeRequest: current().closeRequest + 1 });
      return false;
    },
    closedCount: () => closed,
    async getSnapshot() {
      return structuredClone(current());
    },
    async subscribe(onEnvelope) {
      const now = current();
      subscribers.add(onEnvelope);
      if (seq === scriptEnd) {
        for (const envelope of scenario.script) {
          schedule(() => onEnvelope(structuredClone(envelope)));
        }
        return structuredClone(start);
      }
      // As Rust does: a hello with the snapshot's seq takes the next seq.
      const snapshot = structuredClone(now);
      seq += 1;
      state = { ...state, seq };
      const hello: Envelope = { seq, event: { type: "hello", seq: snapshot.seq } };
      schedule(() => onEnvelope(hello));
      return snapshot;
    },
    async select(id) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const node = scenario.nodes.find((n) => n.id === id) ?? problemNodeOf(id) ?? searchSymbolOf(scenario.nodes, id, scenario.search?.generatedSymbols)?.symbol;
      if (!node) throw new ApiFailure({ code: "notFound", message: `mock: no node ${id}` });
      await change("selection", node, { type: "selectionChanged", selection: node });
      focusOrder = ++orders;
      relight();
    },
    async clearSelection() {
      await change("selection", null, { type: "selectionChanged", selection: null });
      focusOrder = ++orders;
      relight();
    },
    async previewNode(id, restore) {
      // As Rust: the node gets the hover; the mock has no screen to leave,
      // so the camera never moves. Tests read the calls back.
      const node = id == null ? null : find(id);
      const g = globalThis as { __atlasPreviewCalls?: { node: string | null; restore: boolean }[] };
      (g.__atlasPreviewCalls ??= []).push({ node: id, restore });
      await change("hover", node, { type: "hoverChanged", hover: node });
    },
    async setLens(lens) {
      await change("lens", lens, { type: "lensChanged", lens });
    },
    async setTimeWindow(window) {
      await change("timeWindow", window, { type: "timeWindowChanged", timeWindow: window });
    },
    async loadCustomLens(path) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "no repository is open" });
      }
      // As Rust: a full path (or ~/), then the file. The mock has no disk:
      // a path with "bad" in it fails with a line number, any other works.
      if (!/^(\/|~\/|[A-Za-z]:[\\/])/.test(path.trim())) {
        throw new ApiFailure({ code: "refused", message: "give the full path of the file (starting with / or ~/)" });
      }
      if (path.includes("bad")) {
        throw new ApiFailure({ code: "refused", message: 'line 3: the value "x" is not a number (only numbers are supported)' });
      }
      await change("lens", "custom", { type: "lensChanged", lens: "custom" });
      // Two disk-free sample files with equal ranges and row counts. A
      // replacement still changes a value when Custom is already selected.
      customValues = path.endsWith(".json") ? [0, 75, 100] : [0, 25, 100];
      const history = current().history;
      publish({ type: "historyChanged", history: { ...history, generation: history.generation + 1 } });
      return { rows: customValues.length, hasHeight: false };
    },
    async listLenses() {
      // Values only while a ready index is open, as in Rust.
      // The last good city stays on the map while it updates or fails, so
      // the legend keeps its values (#489).
      const phase = current().index.phase;
      const shown = current().repo != null && (phase === "ready" || phase === "updating" || phase === "error");
      const ready = current().repo != null && phase === "ready";
      const lenses = structuredClone(mockLenses(shown ? (scenario.lensUnits ?? SMALL_UNITS) : null, connectedPhase(current().links.phase)));
      const custom = lenses.find(lens => lens.id === "custom");
      if (custom && customValues) custom.note = null;
      if (ready && scenario.manyImports === true) {
        // links-many: the class counts come from the tools' answers and the
        // file count the status shows (#587). The other scenarios keep their
        // made-up counts (#542 and #564 own those).
        const files = current().index.done;
        if (files > 0) {
          alignClassCounts(lenses, countsFromTools(files, await links.listCycles(false, false), await links.listUnused(true)));
        }
      }
      return lenses;
    },
    async setMode(mode) {
      await change("mode", mode, { type: "modeChanged", mode });
    },
    async setTheme(theme) {
      await change("theme", theme, { type: "themeChanged", theme });
    },
    async setReducedMotion(reducedMotion) {
      await change("reducedMotion", reducedMotion, { type: "reducedMotionChanged", reducedMotion });
    },
    async setDockedSizes({ left, right }) {
      // Clamped as Rust clamps (crates/atlas-app/src/layout.rs). The mock
      // does not know the layout, so it never refuses.
      const now = current().docked;
      const docked = {
        left: left == null ? now.left : Math.min(552, Math.max(72, Math.round(left))),
        right: right == null ? now.right : right <= 0 ? 0 : Math.min(1600, Math.max(320, Math.round(right))),
      };
      await change("docked", docked, { type: "dockedSizesChanged", docked });
    },
    async setMapInsets(insets) {
      // Unlike Rust, no event: the page sends its insets on every start, and
      // an event would shift the `seq` the scenarios and their specs script
      // (#127). The value is kept, so a test can read it with getSnapshot.
      state = { ...state, insets: { ...insets } };
    },
    // The mock indexes instantly: indexing, then ready.
    async openRepository(path) {
      // As Rust: one repository per window, but an empty one is replaced (#137).
      const empty = current().index.phase === "ready" && current().index.done === 0;
      if (current().repo != null && !empty) {
        throw new ApiFailure({ code: "refused", message: "mock: a repository is already open" });
      }
      if (path === "") throw new ApiFailure({ code: "refused", message: "mock: no such folder" });
      const name = path.split(/[\\/]/).filter((p) => p !== "").pop() ?? "repository";
      const repo = {
        name,
        branch: null,
        rootLabel: path,
        levels: LEVELS.slice(LEVELS.indexOf(opening())),
        git: "none" as const,
      };
      customValues = undefined;
      publish({ type: "repoChanged", repo });
      publish({ type: "indexChanged", index: { ...INDEXING } });
      publish({ type: "indexChanged", index: { ...INDEXING, phase: "ready", stage: null, done: 3 } });
      touchRecent(path);
    },
    async listRecent() {
      return structuredClone(recent);
    },
    async openRecent(id) {
      const entry = recent.find((r) => r.id === id);
      if (!entry) throw new ApiFailure({ code: "notFound", message: "mock: no such recent entry" });
      if (!entry.exists) throw refused("no such folder");
      await this.openRepository(entry.displayPath);
    },
    async forgetRecent(id) {
      const i = recent.findIndex((r) => r.id === id);
      if (i < 0) throw new ApiFailure({ code: "notFound", message: "mock: no such recent entry" });
      recent.splice(i, 1);
    },
    simulateDrop(update) {
      // As Rust: the page only hears the hover and the refusal.
      const drop = { ...current().drop, ...update };
      if (update.notice != null) drop.noticeCount = current().drop.noticeCount + 1;
      publish({ type: "dropChanged", drop });
    },
    async rebuildIndex() {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const files = current().index.done;
      publish({ type: "indexChanged", index: { ...INDEXING } });
      publish({ type: "indexChanged", index: { ...INDEXING, phase: "ready", stage: null, done: files } });
    },
    // A SCIP index (#457): a path ending in `.scip` is used (8 of 10
    // documents, 2 stale), any other is refused; `null` forgets it.
    async useScipIndex(path) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      if (path != null && path.trim() === "") {
        throw new ApiFailure({ code: "refused", message: "mock: cannot read the SCIP index" });
      }
      const links = current().links;
      const file = path?.split(/[\\/]/).pop() ?? "";
      const scip: ScipStatus | null =
        path == null
          ? null
          : file.endsWith(".scip")
            ? { phase: "used", file, documents: 10, used: 8, empty: 0, stale: 2, reason: null, replaced: 0 }
            : {
                phase: "refused",
                file,
                documents: 0,
                used: 0,
                empty: 0,
                stale: 0,
                reason: "the SCIP index is refused: it was made for another repository",
                replaced: 0,
              };
      publish({ type: "linksChanged", links: { ...links, generation: links.generation + 1, scip } });
    },
    // Navigation (#129): no flight; the fake location and camera move at
    // once, and the history works like Rust's.
    async flyTo(target) {
      const node = find(target.node);
      await navigate(node, target.level ?? natural(node));
    },
    async jumpToLevel(asked) {
      requireRepo();
      // A level the project skips gives the nearest one it has, as in Rust.
      const level = LEVELS[Math.max(LEVELS.indexOf(asked), LEVELS.indexOf(opening()))];
      await navigateTo({ ...current().location, level }, current().camera.centre as [number, number], level);
    },
    async goUp() {
      requireRepo();
      const i = LEVELS.indexOf(current().location.level);
      if (i > LEVELS.indexOf(opening())) await this.jumpToLevel(LEVELS[i - 1]);
    },
    async zoomInto(id) {
      const node = find(id);
      const deep = node.kind === "file" && LEVELS.indexOf(current().location.level) >= LEVELS.indexOf("symbols");
      await navigate(node, deep ? "code" : natural(node));
    },
    async fitAll() {
      const level = current().repo == null ? "systems" : opening();
      await navigateTo({ ...current().location, level }, [0, 0], level);
    },
    async setHeading(heading) {
      if (!Number.isFinite(heading)) throw refused("the heading is not a number");
      const loc = current().location;
      record();
      await moveTo(loc, { ...current().camera, heading });
    },
    async panTo(centre) {
      if (!centre.every(Number.isFinite)) throw refused("the centre is not a number");
      const cam = current().camera;
      await moveTo(current().location, cameraAt(centre, current().location.level, cam.heading as number));
    },
    async historyBack() {
      await step(back, forward);
    },
    async historyForward() {
      await step(forward, back);
    },
  };

  // Navigation helpers.

  function requireRepo() {
    if (current().repo == null) {
      throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
    }
  }

  function find(id: string): NodeRef {
    requireRepo();
    const node =
      [SMALL_UNIT, SMALL_MODULE, ...scenario.nodes].find((n) => n.id === id) ??
      problemNodeOf(id) ??
      searchSymbolOf(scenario.nodes, id, scenario.search?.generatedSymbols)?.symbol;
    if (!node) throw new ApiFailure({ code: "notFound", message: `mock: no node ${id}` });
    return node;
  }

  /** The level the project opens at (SDD 4.2): one file at Symbols, under 30 at Files. */
  function opening(): ZoomLevel {
    const files = scenario.nodes.length;
    return files === 1 ? "symbols" : files < 30 ? "files" : "systems";
  }

  function natural(node: NodeRef): ZoomLevel {
    return node.kind === "unit" ? "modules" : node.kind === "module" ? "files" : "symbols";
  }

  /** A file sits at a fixed spot; its unit and module around it. */
  function spot(node: NodeRef): [number, number] {
    const i = scenario.nodes.indexOf(node);
    return i < 0 ? [0, 0] : [10 * (i + 1), -10 * (i + 1)];
  }

  function navigate(askedNode: NodeRef, asked: ZoomLevel) {
    // A search hit's symbol is framed by its file, as in Rust.
    const node = askedNode.kind === "symbol" ? (searchSymbolOf(scenario.nodes, askedNode.id, scenario.search?.generatedSymbols)?.file ?? askedNode) : askedNode;
    // A level the project skips gives the nearest one it has, as in Rust.
    const level = LEVELS[Math.max(LEVELS.indexOf(asked), LEVELS.indexOf(opening()))];
    const location: Location = {
      level,
      unit: SMALL_UNIT,
      module: node.kind === "unit" ? null : SMALL_MODULE,
      file: node.kind === "file" ? node : null,
      symbol: null,
    };
    return navigateTo(location, spot(node), level);
  }

  function here(): Place {
    const s = current();
    return { location: s.location, camera: s.camera, selection: s.selection };
  }

  /** The place now goes on the back list; a new place clears forward. */
  function record() {
    back.push(here());
    if (back.length > HISTORY_CAP) back.shift();
    forward.length = 0;
  }

  async function navigateTo(location: Location, centre: [number, number], level: ZoomLevel) {
    const camera = cameraAt(centre, level, current().camera.heading as number);
    if (JSON.stringify(here()) === JSON.stringify({ ...here(), location, camera })) return;
    record();
    await moveTo(location, camera);
  }

  async function moveTo(location: Location, camera: CameraSummary) {
    await change("location", location, { type: "locationChanged", location });
    await change("camera", camera, { type: "cameraChanged", camera });
  }

  async function step(from: Place[], to: Place[]) {
    const place = from.pop();
    if (!place) return;
    to.push(here());
    if (to.length > HISTORY_CAP) to.shift();
    await moveTo(place.location, place.camera);
    const selection = place.selection ?? null;
    await change("selection", selection, { type: "selectionChanged", selection });
  }
}
