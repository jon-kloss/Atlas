// The one Zustand store of the web layer (#124, SDD 18.8).
//
// Rules:
// - `mirror` is Rust's state. Only `connect` writes it, through `applyEvent`
//   (reduce.ts). Components never write it: a user action calls a command
//   (`api.setLens(...)`), and the event that comes back changes the store.
// - `local` is interface-only state (which panel is open, the shell's
//   configuration). In the docked layout each webview has its own store, so
//   anything two regions must agree on belongs in Rust's snapshot, not here.
// - Components read the store through the one-field hooks in selectors.ts,
//   so a camera event does not re-render the inspector.

import { createStore } from "zustand/vanilla";
import type { Api, Envelope, Snapshot } from "../api/client.ts";
import { DEFAULT_CONFIG, SHELL_EVENT, parseShellConfig, type ShellConfig } from "../shell.ts";
import { ApiFailure } from "../api/backend.ts";
import { DEFAULT_WIDTH } from "../regions/inspectorSize.ts";
import { applyEvent } from "./reduce.ts";

/** How the store stands with Rust. */
export type Connection = "idle" | "connecting" | "live" | "failed";

/** The window layout's own state (#127). Not remembered between runs (M6). */
export interface LayoutState {
  /** The inspector's width as dragged, in CSS pixels; clamped when shown. */
  inspectorWidth: number;
  inspectorCollapsed: boolean;
}

/**
 * The tools the rail offers: Lenses (#135) and Tools (#449: blast radius;
 * path, cycles and unused arrive with their stories).
 */
export type ToolId = "lenses" | "tools";

export interface LocalState {
  /** What the native shell told this webview (shell.ts). */
  shell: ShellConfig;
  layout: LayoutState;
  /** The tool whose panel is open beside the rail, if any (#135). */
  openTool: ToolId | null;
  /** The search box's list is open (#466). */
  searchOpen: boolean;
}

export interface AtlasState {
  /** Rust's state; null until the first snapshot. Written only by `connect`. */
  mirror: Snapshot | null;
  local: LocalState;
  connection: Connection;
  /** Why the last attempt to connect failed. */
  error: string | null;
}

export type AtlasStore = ReturnType<typeof createAtlasStore>;

export function createAtlasStore() {
  return createStore<AtlasState>()(() => ({
    mirror: null,
    local: {
      shell: { ...DEFAULT_CONFIG },
      layout: { inspectorWidth: DEFAULT_WIDTH, inspectorCollapsed: false },
      openTool: null,
      searchOpen: false,
    },
    connection: "idle",
    error: null,
  }));
}

/** The page's store. Tests make their own with `createAtlasStore`. */
export const atlasStore: AtlasStore = createAtlasStore();

/** Sets interface-only state. Never touches `mirror`. */
export function setLocal(update: Partial<LocalState>, store: AtlasStore = atlasStore): void {
  store.setState((s) => ({ local: { ...s.local, ...update } }));
}

/** Sets the window layout's state (#127). */
export function setLayout(update: Partial<LayoutState>, store: AtlasStore = atlasStore): void {
  store.setState((s) => ({ local: { ...s.local, layout: { ...s.local.layout, ...update } } }));
}

export interface ConnectOptions {
  /** Wait before trying again after a failure, ms; doubles up to 8 s. */
  retryMs?: number;
  /** How the wait is done (tests pass their own). */
  sleep?: (ms: number) => Promise<void>;
}

const connections = new WeakMap<AtlasStore, Promise<void>>();

/**
 * Subscribes to Rust's events, seeds `mirror` from the snapshot and applies
 * each envelope as it arrives. Idempotent per store: React's StrictMode runs
 * effects twice, and a second call returns the first call's promise. A page
 * reload starts a fresh page that calls this again; Rust then replaces the
 * webview's old stream. A `busy` answer or a failure outside the API (a
 * chunk that did not load) is tried again, waiting longer each time; any
 * other API error is final and leaves the store `failed`. The promise
 * resolves once the first snapshot is in, or on that final failure.
 */
export function connect(
  api: Api,
  store: AtlasStore = atlasStore,
  options: ConnectOptions = {},
): Promise<void> {
  const existing = connections.get(store);
  if (existing) return existing;
  const running = run(api, store, options);
  connections.set(store, running);
  return running;
}

async function run(api: Api, store: AtlasStore, options: ConnectOptions): Promise<void> {
  watchShell(store);
  const sleep = options.sleep ?? ((ms: number) => new Promise<void>((r) => setTimeout(r, ms)));
  let wait = options.retryMs ?? 500;
  for (;;) {
    store.setState({ connection: "connecting" });
    // Envelopes can be delivered before `subscribe` resolves (client.ts
    // hands over the ones it held as soon as it knows the snapshot): keep
    // them until the mirror exists.
    let early: Envelope[] | null = [];
    const onEnvelope = (envelope: Envelope) => {
      if (early !== null) {
        early.push(envelope);
        return;
      }
      const mirror = store.getState().mirror;
      if (mirror === null) return;
      const next = applyEvent(mirror, envelope);
      if (next !== mirror) store.setState({ mirror: next });
    };
    try {
      const snapshot = await api.subscribe(onEnvelope);
      const mirror = early.reduce(applyEvent, snapshot);
      early = null;
      store.setState({ mirror, connection: "live", error: null });
      return;
    } catch (e: unknown) {
      early = null;
      store.setState({ connection: "failed", error: e instanceof Error ? e.message : String(e) });
      if (e instanceof ApiFailure && e.error.code !== "busy") {
        console.error("state: could not subscribe", e);
        return;
      }
      console.warn(`state: could not subscribe, trying again in ${wait} ms`, e);
      await sleep(wait);
      wait = Math.min(wait * 2, 8000);
    }
  }
}

/** Keeps `local.shell` equal to what the shell put on the window. */
function watchShell(store: AtlasStore): void {
  if (typeof window === "undefined") return;
  const read = () =>
    setLocal({ shell: parseShellConfig((window as { __ATLAS_SHELL__?: unknown }).__ATLAS_SHELL__) }, store);
  window.addEventListener(SHELL_EVENT, read);
  read();
}

/** Opens a tool's panel, or closes it when `tool` is already open (#135). */
export function toggleTool(tool: ToolId, store: AtlasStore = atlasStore): void {
  store.setState((s) => ({
    local: { ...s.local, openTool: s.local.openTool === tool ? null : tool },
  }));
}

/** Closes the open tool's panel and puts the focus back on its rail button (#549). */
export function closeTool(store: AtlasStore = atlasStore): void {
  const open = store.getState().local.openTool;
  if (open == null) return;
  store.setState((s) => ({ local: { ...s.local, openTool: null } }));
  if (typeof document !== "undefined") {
    document.querySelector<HTMLElement>(`.rail-tool[data-tool="${open}"]`)?.focus();
  }
}

/** Opens or closes the search box's list (#466). */
export function setSearchOpen(open: boolean, store: AtlasStore = atlasStore): void {
  if (store.getState().local.searchOpen === open) return;
  setLocal({ searchOpen: open }, store);
}
