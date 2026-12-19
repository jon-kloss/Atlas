// The web mirror of Rust's session state (#124, SDD 18.8). Pure: no React,
// no Tauri, so Node's test runner loads it directly. The same function as
// `Snapshot::apply` in crates/atlas-api/src/state.rs; the shared fixture
// (fixture.json, written by a Rust test) keeps the two equal.
//
// Kept free of enums and other non-erasable syntax (Node type stripping).

import type { ApiEvent, Envelope, Snapshot } from "../api/bindings.ts";

/** The mirror is a snapshot whose `seq` is the last event applied. */
export type Mirror = Snapshot;

/**
 * The mirror after `envelope`. An envelope at or below the mirror's `seq` is
 * already in it (a duplicate, or out of order) and changes nothing; the
 * same object comes back, so a store sees no change.
 */
export function applyEvent(mirror: Mirror, envelope: Envelope): Mirror {
  if (envelope.seq <= mirror.seq) return mirror;
  return { ...applyChange(mirror, envelope.event), seq: envelope.seq };
}

/**
 * The snapshot with one event's field replaced. Only that field gets a new
 * object, so a selector on any other field keeps its value and its
 * component does not re-render.
 */
export function applyChange(s: Snapshot, e: ApiEvent): Snapshot {
  switch (e.type) {
    case "hello":
      return s;
    case "repoChanged":
      return { ...s, repo: e.repo ?? null };
    case "indexChanged":
      return { ...s, index: e.index };
    case "selectionChanged":
      return { ...s, selection: e.selection ?? null };
    case "hoverChanged":
      return { ...s, hover: e.hover ?? null };
    case "focusChanged":
      return { ...s, focus: e.focus ?? null };
    case "locationChanged":
      return { ...s, location: e.location };
    case "cameraChanged":
      return { ...s, camera: e.camera };
    case "lensChanged":
      return { ...s, lens: e.lens };
    case "timeWindowChanged":
      return { ...s, timeWindow: e.timeWindow };
    case "modeChanged":
      return { ...s, mode: e.mode };
    case "themeChanged":
      return { ...s, theme: e.theme };
    case "reducedMotionChanged":
      return { ...s, reducedMotion: e.reducedMotion };
    case "lowPowerChanged":
      return { ...s, lowPower: e.lowPower };
    case "insetsChanged":
      return { ...s, insets: e.insets };
    case "dockedSizesChanged":
      return { ...s, docked: e.docked };
    case "filesChanged":
      return { ...s, changedFiles: e.changedFiles };
    case "layoutChanged":
      return { ...s, layoutGeneration: e.layoutGeneration };
    case "liveUpdatesChanged":
      return { ...s, liveUpdates: e.liveUpdates };
    case "linksChanged":
      return { ...s, links: e.links };
    case "historyChanged":
      return { ...s, history: e.history };
    case "fileChangedOnDisk":
      return { ...s, diskChange: e.diskChange };
    case "frameStats":
      return { ...s, frameRate: e.fps ?? null };
    case "dropChanged":
      return { ...s, drop: e.drop };
    case "unsavedChanged":
      return { ...s, unsaved: e.unsaved };
    case "closeRequested":
      return { ...s, closeRequest: e.closeRequest };
    case "codeRequested":
      return { ...s, codeRequest: e.codeRequest ?? null };
    case "highlightChanged":
      return { ...s, highlight: e.highlight ?? null };
    case "focusLinksChanged":
      return { ...s, focusLinks: e.focusLinks };
    default:
      // An event this page does not know yet (a newer shell): ignored, so
      // an old page keeps working.
      return s;
  }
}

/** The mirror the store starts from before any snapshot: Rust's defaults. */
export const EMPTY_SNAPSHOT: Snapshot = {
  seq: 0,
  repo: null,
  index: { phase: "noRepo", stage: null, done: 0, total: null, parseProblems: 0, error: null },
  selection: null,
  hover: null,
  focus: null,
  location: { level: "systems", unit: null, module: null, file: null, symbol: null },
  timeWindow: "days90",
  camera: {
    centre: [0, 0],
    heading: 0,
    tilt: 0,
    frame: [
      [0, 0],
      [0, 0],
      [0, 0],
      [0, 0],
    ],
  },
  lens: "structure",
  mode: "3d",
  theme: "night",
  reducedMotion: false,
  lowPower: false,
  insets: { left: 0, top: 0, right: 0, bottom: 0 },
  docked: { left: 72, right: 420 },
  changedFiles: { generation: 0, nodes: [], more: false },
  layoutGeneration: 0,
  liveUpdates: { on: false, reason: null },
  links: { phase: "off", measuresCurrent: false, generation: 0, nodes: [], more: false, scip: null },
  history: {
    phase: "off",
    commits: 0,
    blameDone: 0,
    blameTotal: 0,
    complete: false,
    oldestTime: null,
    generation: 0,
  },
  diskChange: { generation: 0, node: null, diskHash: null, deleted: false },
  frameRate: null,
  highlight: null,
  drop: { hover: false, notice: null, noticeCount: 0 },
  unsaved: [],
  closeRequest: 0,
  codeRequest: null,
  focusLinks: { includePossible: false, lit: null },
};
