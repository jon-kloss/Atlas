// One hook per mirrored field (#124). Each selects a single field, so a
// component re-renders only when that field changes: an event replaces only
// its own field (reduce.ts), and every other field keeps its object.
//
// Zustand 5 compares selector results with Object.is: a selector that builds
// a new object or array on every call loops. Select one field as here, or
// wrap a selector that builds one in `useShallow` from `zustand/react/shallow`.

import { useStore } from "zustand";
import type {
  DockedSizes,
  CameraSummary,
  ChangedFiles,
  CodeRequest,
  DiskChange,
  DropState,
  FocusLinks,
  Highlight,
  IndexState,
  LensId,
  History,
  Links,
  LiveUpdates,
  Location,
  MapInsets,
  MapMode,
  NodeId,
  NodeRef,
  RepoInfo,
  Snapshot,
  Theme,
  TimeWindow,
} from "../api/client.ts";
import type { ShellConfig } from "../shell.ts";
import { EMPTY_SNAPSHOT } from "./reduce.ts";
import {
  atlasStore,
  type AtlasState,
  type AtlasStore,
  type Connection,
  type LayoutState,
  type ToolId,
} from "./store.ts";

function field<K extends keyof Snapshot>(key: K) {
  return (s: AtlasState): Snapshot[K] => (s.mirror ?? EMPTY_SNAPSHOT)[key];
}

const pick = {
  selection: field("selection"),
  hover: field("hover"),
  focus: field("focus"),
  location: field("location"),
  camera: field("camera"),
  lens: field("lens"),
  timeWindow: field("timeWindow"),
  mode: field("mode"),
  theme: field("theme"),
  index: field("index"),
  repo: field("repo"),
  lowPower: field("lowPower"),
  insets: field("insets"),
  docked: field("docked"),
  changedFiles: field("changedFiles"),
  layoutGeneration: field("layoutGeneration"),
  highlight: field("highlight"),
  focusLinks: field("focusLinks"),
  liveUpdates: field("liveUpdates"),
  links: field("links"),
  history: field("history"),
  diskChange: field("diskChange"),
  frameRate: field("frameRate"),
  drop: field("drop"),
  unsaved: field("unsaved"),
  closeRequest: field("closeRequest"),
  codeRequest: field("codeRequest"),
  seq: field("seq"),
};

/** The building with the keyboard focus on the map (#132). */
export const useMapFocus = (store: AtlasStore = atlasStore): NodeRef | null =>
  useStore(store, pick.focus) ?? null;

export const useSelection = (store: AtlasStore = atlasStore): NodeRef | null =>
  useStore(store, pick.selection) ?? null;
export const useHover = (store: AtlasStore = atlasStore): NodeRef | null =>
  useStore(store, pick.hover) ?? null;
export const useLocation = (store: AtlasStore = atlasStore): Location =>
  useStore(store, pick.location);
export const useCamera = (store: AtlasStore = atlasStore): CameraSummary =>
  useStore(store, pick.camera);
export const useLens = (store: AtlasStore = atlasStore): LensId => useStore(store, pick.lens);
/** The time window of the windowed Git lenses (#558). */
export const useTimeWindow = (store: AtlasStore = atlasStore): TimeWindow => useStore(store, pick.timeWindow);
export const useMode = (store: AtlasStore = atlasStore): MapMode => useStore(store, pick.mode);
export const useTheme = (store: AtlasStore = atlasStore): Theme => useStore(store, pick.theme);
/**
 * The theme to show: Rust's once the snapshot is in, the shell's start-up
 * theme before that (so the page never falls back to Night first).
 */
export const useActiveTheme = (store: AtlasStore = atlasStore): Theme =>
  useStore(store, (s) => s.mirror?.theme ?? s.local.shell.theme);
export const useIndex = (store: AtlasStore = atlasStore): IndexState =>
  useStore(store, pick.index);
export const useRepo = (store: AtlasStore = atlasStore): RepoInfo | null =>
  useStore(store, pick.repo) ?? null;
export const useLowPower = (store: AtlasStore = atlasStore): boolean =>
  useStore(store, pick.lowPower);
export const useInsets = (store: AtlasStore = atlasStore): MapInsets =>
  useStore(store, pick.insets);
/** The docked columns' wanted widths (#128), shared by the docked webviews. */
export const useDockedSizes = (store: AtlasStore = atlasStore): DockedSizes =>
  useStore(store, pick.docked);
/** The nodes the last change on disk touched; refresh panels showing them. */
export const useChangedFiles = (store: AtlasStore = atlasStore): ChangedFiles =>
  useStore(store, pick.changedFiles);
/** What is lit on the map (#348): the legend's first line and the minimap marks; null when nothing is. */
export const useHighlight = (store: AtlasStore = atlasStore): Highlight | null =>
  useStore(store, pick.highlight) ?? null;
/** The focus (#536): what the selection lights, and the Possible toggle. */
/** An older shell sends no focus: nothing lit, Possible off. */
const NO_FOCUS: FocusLinks = { includePossible: false, lit: null };
export const useFocusLinks = (store: AtlasStore = atlasStore): FocusLinks =>
  useStore(store, pick.focusLinks) ?? NO_FOCUS;
/** Moves when plots are added, removed or moved: the minimap fetches again. */
export const useLayoutGeneration = (store: AtlasStore = atlasStore): number =>
  useStore(store, pick.layoutGeneration);
/** Whether changes on disk reach the map, and why not. */
export const useLiveUpdates = (store: AtlasStore = atlasStore): LiveUpdates =>
  useStore(store, pick.liveUpdates);
/**
 * The connections of the open repository (#422): where they are, whether
 * their measures are current, and the files whose connections changed last
 * (`generation` moves with them: refresh panels that show connections).
 */
export const useLinks = (store: AtlasStore = atlasStore): Links => useStore(store, pick.links);
/**
 * The git history of the open repository (#443): where reading it is, how
 * far back it goes and whether it is whole (`generation` moves when history
 * data in the map's graph changed: refresh lenses and panels that show it).
 * Counts only: no author name reaches the page through this.
 */
export const useHistory = (store: AtlasStore = atlasStore): History =>
  useStore(store, pick.history);
/**
 * The last change on disk to a file open in the code panel, not by Atlas
 * (#142): the panel offers reload, keep mine, or compare.
 */
export const useDiskChange = (store: AtlasStore = atlasStore): DiskChange =>
  useStore(store, pick.diskChange);
/** The map's frame rate, once a second, only with `--show-frame-rate` (#136). */
export const useFrameRate = (store: AtlasStore = atlasStore): number | null =>
  useStore(store, pick.frameRate) ?? null;
/** The drop target's state (#137): a drag over the window, a refused drop. */
export const useDrop = (store: AtlasStore = atlasStore): DropState => useStore(store, pick.drop);
/** The files with unsaved edits in the code panel, as Rust knows them (#144). */
export const useUnsaved = (store: AtlasStore = atlasStore): NodeId[] => useStore(store, pick.unsaved);
/** Counts the window's close requests held back for unsaved edits (#144). */
export const useCloseRequest = (store: AtlasStore = atlasStore): number => useStore(store, pick.closeRequest);
/** The last request to show code at a line (#528); `null` before the first. */
export const useCodeRequest = (store: AtlasStore = atlasStore): CodeRequest | null => useStore(store, pick.codeRequest) ?? null;
/** The `seq` of the last event in the mirror. */
export const useSeq = (store: AtlasStore = atlasStore): number => useStore(store, pick.seq);
export const useConnection = (store: AtlasStore = atlasStore): Connection =>
  useStore(store, (s) => s.connection);
export const useShellConfig = (store: AtlasStore = atlasStore): ShellConfig =>
  useStore(store, (s) => s.local.shell);
export const useLayoutState = (store: AtlasStore = atlasStore): LayoutState =>
  useStore(store, (s) => s.local.layout);
export const useOpenTool = (store: AtlasStore = atlasStore): ToolId | null =>
  useStore(store, (s) => s.local.openTool);
/** Whether the search box's list is open (#466). */
export const useSearchOpen = (store: AtlasStore = atlasStore): boolean =>
  useStore(store, (s) => s.local.searchOpen);
