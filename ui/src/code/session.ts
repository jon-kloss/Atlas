// The code panel's open files (#143). One module-level session outlives the
// Code tab's React tree: switching to Overview and back keeps every open
// file, its scroll position and (for recent files) its editor state.
//
// Memory rule (plan trap): twenty tabs of 5 MB would be 100 MB in the
// webview. Only the FULL_STATE_TABS most recently used tabs keep a full
// `EditorState`; an older tab keeps its text only. #144: a tab with unsaved
// edits must keep its state (undo history), so eviction must skip tabs
// whose `dirty` flag is set. Nothing is edited in this story.
//
// The page never holds the frame's bytes or its decoded text beside the
// editor document: `show` creates the state from the text and lets go of it.

import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { api as realApi, type Api, type FileMeta, type NodeRef } from "../api/client.ts";
import type { FileFrame, SpansFrame } from "../api/frame.ts";
import { FULL_STATE_TABS } from "./constants.ts";
import { editorExtensions } from "./editorSetup.ts";
import { setSpans } from "./highlight.ts";
import { closeTab, mostRecent, openTab, type OpenTab } from "./tabs.ts";

export interface CodeSnapshot {
  tabs: readonly OpenTab[];
  /** The file shown; `null` when none is open. */
  active: string | null;
  /** The active file's metadata (binary and read-only views). */
  meta: FileMeta | null;
  /** Something the panel says instead of, or above, the file. */
  notice: "allUnsaved" | "failed" | null;
  /** Milliseconds from the request to the text on screen, for the last open. */
  openMs: number | null;
}

interface Entry {
  meta: FileMeta;
  /** The text, only while there is no `state`. */
  text: string | null;
  state: EditorState | null;
  spans: SpansFrame | null;
  scrollTop: number;
}

const EMPTY: CodeSnapshot = { tabs: [], active: null, meta: null, notice: null, openMs: null };

export class CodeSession {
  private snap: CodeSnapshot = EMPTY;
  private readonly entries = new Map<string, Entry>();
  private readonly listeners = new Set<() => void>();
  private view: EditorView | null = null;
  private clock = 0;
  private ticket = 0;
  private readonly opening = new Map<string, Promise<FileFrame>>();
  /** A line to scroll to once an editor is attached. */
  private pendingLine: number | null = null;
  /** What to scroll to once the editor is visible and measured (after React rendered). */
  private pendingScroll: { line: number | null; top: number } | null = null;

  constructor(
    private readonly api: Pick<Api, "openFile" | "closeFile" | "highlightFile">,
    private readonly now: () => number = () => performance.now(),
  ) {}

  readonly subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };
  readonly getSnapshot = (): CodeSnapshot => this.snap;

  private set(patch: Partial<CodeSnapshot>): void {
    this.snap = { ...this.snap, ...patch };
    for (const fn of [...this.listeners]) fn();
  }

  /** The editor the Code tab drew. Shows the active file in it. */
  attach(view: EditorView): void {
    this.view = view;
    const entry = this.active();
    if (entry) this.display(entry, this.pendingLine);
    this.pendingLine = null;
  }

  /** The Code tab went away: keep what the editor holds. */
  detach(view: EditorView): void {
    if (this.view !== view) return;
    this.saveActive();
    this.view = null;
  }

  private active(): Entry | null {
    return this.snap.active != null ? (this.entries.get(this.snap.active) ?? null) : null;
  }

  /** Copies the editor's state and scroll position back into the active entry. */
  private saveActive(): void {
    const entry = this.active();
    if (entry && this.view && entry.state) {
      entry.state = this.view.state;
      entry.scrollTop = this.view.scrollDOM.scrollTop;
    }
  }

  private stateOf(entry: Entry): EditorState | null {
    if (entry.state) return entry.state;
    if (entry.text === null) return null;
    let state = EditorState.create({ doc: entry.text, extensions: editorExtensions() });
    if (entry.spans) state = state.update({ effects: setSpans.of(entry.spans) }).state;
    entry.state = state;
    entry.text = null;
    return state;
  }

  /** Puts `entry` in the editor and scrolls to `line` (1-based) or where it was. */
  private display(entry: Entry, line: number | null): void {
    const view = this.view;
    if (!view) {
      this.pendingLine = line;
      return;
    }
    const state = this.stateOf(entry);
    if (!state) return;
    if (view.state !== state) view.setState(state);
    this.pendingScroll = { line, top: entry.scrollTop };
    this.flushScroll();
  }

  /**
   * Applies the scroll the last `display` asked for. The Code tab calls it after
   * every render too: the editor is hidden (no height) until React shows it.
   */
  flushScroll(): void {
    const view = this.view;
    const want = this.pendingScroll;
    if (!view || !want || view.scrollDOM.clientHeight === 0) {
      // happy-dom and a hidden editor have no height: still honour a line request.
      if (view && want && want.line != null && view.dom.isConnected) this.scrollToLine(want.line);
      return;
    }
    this.pendingScroll = null;
    if (want.line != null) this.scrollToLine(want.line);
    else view.scrollDOM.scrollTop = want.top;
  }

  /** Scrolls so `line` (1-based) is near the top, in the top third of the view. */
  scrollToLine(line: number): void {
    const view = this.view;
    if (!view) return;
    const doc = view.state.doc;
    const pos = doc.line(Math.min(Math.max(Math.floor(line), 1), doc.lines)).from;
    view.dispatch({
      effects: EditorView.scrollIntoView(pos, { y: "start", yMargin: Math.round(view.scrollDOM.clientHeight / 3) }),
    });
  }

  /** Frees the states of tabs beyond the most recent few. */
  private trim(): void {
    const keep = mostRecent(this.snap.tabs, FULL_STATE_TABS);
    for (const tab of this.snap.tabs) {
      const entry = this.entries.get(tab.node);
      if (!entry || keep.has(tab.node) || !entry.state || tab.dirty) continue;
      entry.text = entry.state.doc.toString();
      entry.state = null;
    }
  }

  /**
   * Opens (or switches to) `file`, scrolling to `line`. Resolves when the text
   * is shown; the highlight colours arrive after.
   */
  async show(file: NodeRef, line: number | null = null): Promise<void> {
    const ticket = ++this.ticket;
    const t0 = this.now();
    this.saveActive();
    let entry = this.entries.get(file.id);
    if (!entry) {
      try {
        // One open (and one watch) per file, however many requests overlap.
        let pending = this.opening.get(file.id);
        if (!pending) {
          pending = this.api.openFile(file.id);
          this.opening.set(file.id, pending);
        }
        const frame = await pending.finally(() => this.opening.delete(file.id));
        const raced = this.entries.get(file.id);
        if (raced) {
          this.touch(file);
          if (ticket === this.ticket) this.finish(raced, file, line, t0);
          return;
        }
        entry = { meta: frame.meta, text: frame.text, state: null, spans: null, scrollTop: 0 };
      } catch (e) {
        console.error("atlas: could not open the file", e);
        if (ticket === this.ticket) this.set({ notice: "failed" });
        return;
      }
      const opened = openTab(this.snap.tabs, { node: file.id, name: file.name, path: file.path ?? null }, ++this.clock);
      if (!opened.ok) {
        void this.api.closeFile(file.id).catch(() => undefined);
        this.set({ notice: opened.reason });
        return;
      }
      this.entries.set(file.id, entry);
      if (opened.closed != null) this.release(opened.closed);
      this.snap = { ...this.snap, tabs: opened.tabs };
    } else {
      const touched = openTab(this.snap.tabs, { node: file.id, name: file.name, path: file.path ?? null }, ++this.clock);
      if (touched.ok) this.snap = { ...this.snap, tabs: touched.tabs };
    }
    if (ticket !== this.ticket) {
      this.set({});
      return;
    }
    this.finish(entry, file, line, t0);
  }

  private touch(file: NodeRef): void {
    const touched = openTab(this.snap.tabs, { node: file.id, name: file.name, path: file.path ?? null }, ++this.clock);
    if (touched.ok) this.snap = { ...this.snap, tabs: touched.tabs };
  }

  private finish(entry: Entry, file: NodeRef, line: number | null, t0: number): void {
    this.snap = { ...this.snap, active: file.id };
    this.display(entry, line);
    this.trim();
    this.set({ meta: entry.meta, notice: null, openMs: this.now() - t0 });
    if (entry.meta.hasText && !entry.spans) void this.highlight(file.id);
  }

  private async highlight(node: string): Promise<void> {
    try {
      const spans = await this.api.highlightFile(node);
      const entry = this.entries.get(node);
      if (!entry) return;
      entry.spans = spans;
      if (this.snap.active === node && this.view && entry.state && this.view.state === entry.state) {
        this.view.dispatch({ effects: setSpans.of(spans) });
        entry.state = this.view.state;
      } else if (entry.state) {
        entry.state = entry.state.update({ effects: setSpans.of(spans) }).state;
      }
    } catch (e) {
      console.error("atlas: could not highlight the file", e);
    }
  }

  private release(node: string): void {
    this.entries.delete(node);
    void this.api.closeFile(node).catch(() => undefined);
  }

  /** Switches to a tab already open. */
  activate(node: string): void {
    const tab = this.snap.tabs.find((t) => t.node === node);
    if (!tab || node === this.snap.active) return;
    this.saveActive();
    const touched = openTab(this.snap.tabs, tab, ++this.clock);
    if (touched.ok) this.snap = { ...this.snap, tabs: touched.tabs };
    const entry = this.entries.get(node);
    this.snap = { ...this.snap, active: node };
    if (entry) this.display(entry, null);
    this.trim();
    this.set({ meta: entry?.meta ?? null, notice: null });
  }

  /** Closes a tab; the most recently used remaining tab is shown. */
  close(node: string): void {
    const tab = this.snap.tabs.find((t) => t.node === node);
    if (!tab) return;
    if (node === this.snap.active) this.saveActive();
    const tabs = closeTab(this.snap.tabs, node);
    this.release(node);
    let active = this.snap.active;
    if (active === node) {
      active = tabs.slice().sort((a, b) => b.lastUsed - a.lastUsed)[0]?.node ?? null;
    }
    this.snap = { ...this.snap, tabs, active };
    const entry = active != null ? (this.entries.get(active) ?? null) : null;
    if (entry) this.display(entry, null);
    this.trim();
    this.set({ meta: entry?.meta ?? null, notice: null });
  }

  /** Test helper: the text of an open file, from the editor or the kept text. */
  textOf(node: string): string | null {
    const entry = this.entries.get(node);
    if (!entry) return null;
    if (this.snap.active === node && this.view) return this.view.state.doc.toString();
    return entry.state ? entry.state.doc.toString() : entry.text;
  }

  /** Test helper: how many open files hold a full editor state. */
  fullStates(): number {
    return [...this.entries.values()].filter((e) => e.state).length;
  }
}

/** The page's session, on the real API. */
export const codeSession = new CodeSession(realApi);
