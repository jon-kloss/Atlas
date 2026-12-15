// The code panel's open files (#143, #144). One module-level session outlives
// the Code tab's React tree: switching to Overview and back keeps every open
// file, its scroll position, its edits and its undo history.
//
// Memory rule (#143): twenty tabs of 5 MB would be 100 MB in the webview.
// Only the FULL_STATE_TABS most recently used tabs keep a full `EditorState`;
// an older tab keeps its text only. A tab with unsaved edits, or with a
// change on disk still to settle, always keeps its state (undo history lasts
// until the tab closes, SDD 13.1).
//
// Editing (#144, SDD 13.1): a file Rust did not mark read-only opens
// editable. Its tab is unsaved while the document differs from the one last
// read or written (dirty.ts); Rust hears of every change of that flag
// (`setUnsaved`), for the building's glow and the close-window question.
// Saving sends the document exactly (`\n` separators; Rust restores the
// file's own endings and byte-order mark) with the hash the editor last saw,
// so a change made elsewhere is never overwritten: Rust answers `conflict`.
// A change on disk reloads a tab with no edits and asks about one with edits
// (reload, keep mine, compare).

import { EditorState, Text, type Extension } from "@codemirror/state";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import {
  api as realApi,
  type Api,
  type DiskChange,
  type FileMeta,
  type NodeRef,
  type ReadOnlyReason,
} from "../api/client.ts";
import type { FileFrame, SpansFrame } from "../api/frame.ts";
import { FULL_STATE_TABS } from "./constants.ts";
import { isDirty } from "./dirty.ts";
import { editableExtensions, readOnlyExtensions } from "./editorSetup.ts";
import { setSpans } from "./highlight.ts";
import { jumpMark, setJumpMark } from "./jumpMark.ts";
import { detectIndent } from "./indent.ts";
import { closeTab, mostRecent, openTab, type OpenTab } from "./tabs.ts";

/** Milliseconds after the last edit before the text is highlighted again. */
export const REHIGHLIGHT_MS = 200;

/** A short note about the active file, shown above the editor. */
export type FileNote =
  | { kind: "saved" }
  | { kind: "reloaded" }
  | { kind: "deletedOnDisk" }
  | { kind: "saveFailed" }
  | { kind: "jumped"; line: number }
  | { kind: "refused"; reason: ReadOnlyReason };

/** A change on disk to a tab with unsaved edits, not settled yet. */
export interface DiskConflict {
  /** Hash on disk now; `null` when the file is gone. */
  diskHash: string | null;
  deleted: boolean;
  /** The text on disk now, for Compare; `null` while it loads or when gone. */
  diskText: string | null;
}

/** What the panel shows about the active file. */
export interface ActiveFile {
  editable: boolean;
  dirty: boolean;
  saving: boolean;
  /** Deleted on disk; Save writes it again. */
  deleted: boolean;
  conflict: DiskConflict | null;
  note: FileNote | null;
}

/** A question the panel asks before it closes something (#144). */
export type Prompt =
  | { kind: "closeTab"; node: string; name: string }
  | { kind: "closeWindow"; names: string[] };

export interface CodeSnapshot {
  tabs: readonly OpenTab[];
  /** The file shown; `null` when none is open. */
  active: string | null;
  /** The active file's metadata (binary and read-only views). */
  meta: FileMeta | null;
  /** Editing state of the active file; `null` when none is open. */
  file: ActiveFile | null;
  /** Something the panel says instead of, or above, the file. */
  notice: "allUnsaved" | "failed" | null;
  /** Milliseconds from the request to the text on screen, for the last open. */
  openMs: number | null;
  /** The question waiting for an answer, if any. */
  prompt: Prompt | null;
  /** The active file is shown side by side with the text on disk. */
  comparing: boolean;
}

interface Entry {
  node: string;
  meta: FileMeta;
  /** The text, only while there is no `state`. */
  text: string | null;
  state: EditorState | null;
  spans: SpansFrame | null;
  scrollTop: number;
  editable: boolean;
  /** The document last read from or written to disk; `null`: nothing on disk matches. */
  saved: Text | null;
  /** The hash the next save expects on disk; `null` when the file is gone. */
  diskHash: string | null;
  deleted: boolean;
  dirty: boolean;
  saving: boolean;
  conflict: DiskConflict | null;
  note: FileNote | null;
  /** Counts document changes, so a late highlight answer can tell it is stale. */
  version: number;
  /** Highlighting was skipped (the #140 limits): do not ask again after edits. */
  noHighlight: boolean;
  timer: ReturnType<typeof setTimeout> | null;
}

const EMPTY: CodeSnapshot = {
  tabs: [],
  active: null,
  meta: null,
  file: null,
  notice: null,
  openMs: null,
  prompt: null,
  comparing: false,
};

type SessionApi = Pick<
  Api,
  | "openFile"
  | "readFile"
  | "statFile"
  | "closeFile"
  | "highlightFile"
  | "highlightText"
  | "saveFile"
  | "setUnsaved"
  | "confirmClose"
>;

/** What `save` came to. */
export type SaveResult = "saved" | "conflict" | "refused" | "failed" | "nothing";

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
  /** The last disk change handled, by generation. */
  private diskGeneration = 0;
  /** The user typed since the active file was shown: Tab indents from then on. */
  private typed = false;
  /** `setUnsaved` calls, in order; awaited before the window is let close. */
  private unsavedSync: Promise<void> = Promise.resolve();
  /** The last `closeRequest` counter seen; `null` before the first. */
  private closeSeen: number | null = null;

  constructor(
    private readonly api: SessionApi,
    private readonly now: () => number = () => performance.now(),
    private readonly rehighlightMs: number = REHIGHLIGHT_MS,
  ) {}

  readonly subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };
  readonly getSnapshot = (): CodeSnapshot => this.snap;

  private set(patch: Partial<CodeSnapshot>): void {
    this.snap = { ...this.snap, ...patch };
    const entry = this.active();
    const file: ActiveFile | null = entry
      ? {
          editable: entry.editable,
          dirty: entry.dirty,
          saving: entry.saving,
          deleted: entry.deleted,
          conflict: entry.conflict,
          note: entry.note,
        }
      : null;
    const same =
      file != null &&
      this.snap.file != null &&
      (Object.keys(file) as (keyof ActiveFile)[]).every((k) => file[k] === this.snap.file?.[k]);
    if (!same) this.snap = { ...this.snap, file };
    if (!entry && this.snap.comparing) this.snap = { ...this.snap, comparing: false };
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

  /** The current state of `entry`: the editor's when it is shown. */
  private current(entry: Entry): EditorState | null {
    if (this.view && this.snap.active === entry.node && entry.state && this.isShown(entry)) return this.view.state;
    return entry.state;
  }

  /** The editor holds `entry`'s document (and not a state from before an attach). */
  private isShown(entry: Entry): boolean {
    return this.view != null && this.snap.active === entry.node && this.shownEntry === entry;
  }
  private shownEntry: Entry | null = null;

  /** Copies the editor's state and scroll position back into the active entry. */
  private saveActive(): void {
    const entry = this.active();
    if (entry && this.view && entry.state && this.isShown(entry)) {
      entry.state = this.view.state;
      entry.scrollTop = this.view.scrollDOM.scrollTop;
    }
  }

  private extensionsFor(entry: Entry, text: string): Extension[] {
    const jump = EditorView.updateListener.of((u) => this.onJumpUpdate(entry, u));
    if (!entry.editable) return [...readOnlyExtensions(), jump];
    return editableExtensions(detectIndent(text), {
      save: () => void this.save(entry.node),
      update: (u) => this.onUpdate(entry, u),
    }).concat(jump);
  }

  private stateOf(entry: Entry): EditorState | null {
    if (entry.state) return entry.state;
    if (entry.text === null) return null;
    let state = EditorState.create({ doc: entry.text, extensions: this.extensionsFor(entry, entry.text) });
    if (entry.spans) state = state.update({ effects: setSpans.of(entry.spans) }).state;
    entry.state = state;
    // A clean tab's text is what is on disk.
    if (!entry.deleted) entry.saved = state.doc;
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
    this.shownEntry = entry;
    // Tab moves focus until the user types here (CodeMirror's tab focus
    // mode); then it indents, and Esc then Tab still moves focus out.
    this.typed = false;
    if (entry.editable) view.setTabFocusMode(true);
    this.pendingScroll = { line, top: entry.scrollTop };
    this.flushScroll();
  }

  /** Every update of the editable view. */
  private onUpdate(entry: Entry, u: ViewUpdate): void {
    if (!this.typed && u.transactions.some((tr) => tr.isUserEvent("input") || tr.isUserEvent("delete"))) {
      this.typed = true;
      u.view.setTabFocusMode(false);
    }
    if (!u.docChanged || this.shownEntry !== entry) return;
    entry.state = u.state;
    entry.version += 1;
    this.setDirty(entry, isDirty(u.state.doc, entry.saved));
    this.scheduleHighlight(entry);
  }

  /** Records `dirty` and tells Rust when it flips. */
  private setDirty(entry: Entry, dirty: boolean): void {
    if (entry.dirty === dirty) return;
    entry.dirty = dirty;
    if (dirty && entry.note?.kind === "saved") entry.note = null;
    this.snap = { ...this.snap, tabs: this.snap.tabs.map((t) => (t.node === entry.node ? { ...t, dirty } : t)) };
    this.syncUnsaved(entry.node, dirty);
    this.set({});
  }

  /** Tells Rust, in order. A failed mark is tried once more, then logged. */
  private syncUnsaved(node: string, unsaved: boolean): void {
    const send = () => this.api.setUnsaved(node, unsaved);
    this.unsavedSync = this.unsavedSync
      .then(() => send().catch(() => send()))
      .catch((e: unknown) => console.error("atlas: could not mark unsaved", e));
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

  /**
   * Marks `line` (1-based), puts the cursor on it and scrolls so it sits in the
   * top third of the editor. Only the editor's own scroller moves: CodeMirror's
   * `scrollIntoView` effect also scrolls the page's outer containers (#601).
   */
  scrollToLine(line: number): void {
    const view = this.view;
    if (!view) return;
    const doc = view.state.doc;
    const n = Math.min(Math.max(Math.floor(line), 1), doc.lines);
    const pos = doc.line(n).from;
    // A focused editor moves the browser's own selection, which can scroll the
    // outer containers too: put them back.
    const outer: [Element, number][] = [];
    for (let el = view.scrollDOM.parentElement; el; el = el.parentElement) outer.push([el, el.scrollTop]);
    if (view.state.field(jumpMark) !== pos || view.state.selection.main.head !== pos) {
      // No `scrollIntoView` effect: its later measure pass scrolls the outer containers again.
      view.dispatch({ selection: { anchor: pos }, effects: setJumpMark.of(pos) });
    }
    const top = view.lineBlockAt(pos).top - Math.round(view.scrollDOM.clientHeight / 3);
    view.scrollDOM.scrollTop = Math.max(0, top);
    for (const [el, y] of outer) if (el.scrollTop !== y) el.scrollTop = y;
    const entry = this.shownEntry;
    // The Code tab flushes the scroll after every render: change nothing the second time.
    // A save failure, a read-only reason or a deleted-on-disk notice stays: it matters more.
    if (entry && (entry.note == null || (entry.note.kind === "jumped" && entry.note.line !== n))) {
      entry.note = { kind: "jumped", line: n };
      this.set({});
    }
  }

  /** The mark ended (cursor moved, edit): its note goes with it. */
  private onJumpUpdate(entry: Entry, u: ViewUpdate): void {
    if (u.startState.field(jumpMark) != null && u.state.field(jumpMark) == null && entry.note?.kind === "jumped") {
      entry.note = null;
      if (this.shownEntry === entry) this.set({});
    }
  }

  /** Frees the states of tabs beyond the most recent few; never one with edits. */
  private trim(): void {
    const keep = mostRecent(this.snap.tabs, FULL_STATE_TABS);
    for (const tab of this.snap.tabs) {
      const entry = this.entries.get(tab.node);
      if (!entry || keep.has(tab.node) || !entry.state) continue;
      if (entry.dirty || entry.conflict || entry.deleted || entry.saving) continue;
      entry.text = entry.state.doc.toString();
      entry.state = null;
      entry.saved = null;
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
        entry = newEntry(file.id, frame);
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
      this.touch(file);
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
    const switched = this.snap.active !== file.id;
    this.snap = { ...this.snap, active: file.id, comparing: switched ? false : this.snap.comparing };
    this.display(entry, line);
    this.trim();
    this.set({ meta: entry.meta, notice: null, openMs: this.now() - t0 });
    if (entry.meta.hasText && !entry.spans) void this.highlight(entry);
  }

  /** The first colours, from the file on disk. */
  private async highlight(entry: Entry): Promise<void> {
    const version = entry.version;
    try {
      const spans = await this.api.highlightFile(entry.node);
      if (this.entries.get(entry.node) !== entry) return;
      if (spans.meta.skipped != null) entry.noHighlight = true;
      // Typed while the answer was on its way: these spans are for the old text.
      if (entry.version !== version) {
        this.scheduleHighlight(entry);
        return;
      }
      this.applySpans(entry, spans);
    } catch (e) {
      console.error("atlas: could not highlight the file", e);
    }
  }

  private applySpans(entry: Entry, spans: SpansFrame): void {
    entry.spans = spans;
    if (this.isShown(entry) && this.view) {
      this.view.dispatch({ effects: setSpans.of(spans) });
      entry.state = this.view.state;
    } else if (entry.state) {
      entry.state = entry.state.update({ effects: setSpans.of(spans) }).state;
    }
  }

  /** Highlights the edited text once edits stop for a moment (#144). */
  private scheduleHighlight(entry: Entry): void {
    if (entry.noHighlight) return;
    if (entry.timer != null) clearTimeout(entry.timer);
    entry.timer = setTimeout(() => {
      entry.timer = null;
      void this.rehighlight(entry);
    }, this.rehighlightMs);
  }

  private async rehighlight(entry: Entry): Promise<void> {
    const state = this.current(entry);
    if (!state || this.entries.get(entry.node) !== entry) return;
    const version = entry.version;
    try {
      const spans = await this.api.highlightText(entry.node, state.doc.toString());
      if (this.entries.get(entry.node) !== entry) return;
      // Spans for an older text, or stopped by a newer request: the next
      // pause asks again.
      if (entry.version !== version || spans.meta.skipped != null) return;
      this.applySpans(entry, spans);
    } catch (e) {
      console.error("atlas: could not highlight the text", e);
    }
  }

  private release(node: string): void {
    const entry = this.entries.get(node);
    if (entry?.timer != null) clearTimeout(entry.timer);
    if (entry?.dirty) this.syncUnsaved(node, false);
    if (entry && this.shownEntry === entry) this.shownEntry = null;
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
    this.snap = { ...this.snap, active: node, comparing: false };
    if (entry) this.display(entry, null);
    this.trim();
    this.set({ meta: entry?.meta ?? null, notice: null });
  }

  /**
   * The user asked to close a tab: a tab with unsaved edits asks first
   * (Save, Discard, Cancel); any other closes at once.
   */
  requestClose(node: string): void {
    const entry = this.entries.get(node);
    const tab = this.snap.tabs.find((t) => t.node === node);
    if (!entry || !tab) return;
    this.saveActive();
    if (entry.dirty) {
      this.set({ prompt: { kind: "closeTab", node, name: tab.name } });
      return;
    }
    this.close(node);
  }

  /** Closes a tab, edits or not; the most recently used remaining tab is shown. */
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
    const prompt = this.snap.prompt?.kind === "closeTab" && this.snap.prompt.node === node ? null : this.snap.prompt;
    this.snap = { ...this.snap, tabs, active, prompt, comparing: active === this.snap.active && this.snap.comparing };
    const entry = active != null ? (this.entries.get(active) ?? null) : null;
    if (entry) this.display(entry, null);
    this.trim();
    this.set({ meta: entry?.meta ?? null, notice: null });
  }

  /**
   * Saves the file: the document exactly as edited, if the file on disk is
   * the one last read or written (a deleted file is written again). A save
   * in flight keeps the hash and the document it sent, whatever is typed
   * meanwhile.
   */
  async save(node: string | null = this.snap.active): Promise<SaveResult> {
    const entry = node != null ? this.entries.get(node) : undefined;
    if (!entry || !entry.editable || entry.saving) return "nothing";
    if (entry === this.active()) this.saveActive();
    const state = this.current(entry);
    if (!state) return "nothing";
    const doc = state.doc;
    entry.saving = true;
    entry.note = null;
    this.set({});
    let result: SaveResult;
    try {
      const out = await this.api.saveFile(entry.node, entry.deleted ? null : entry.diskHash, doc.toString());
      if (out.type === "saved") {
        entry.diskHash = out.diskHash;
        entry.saved = doc;
        entry.deleted = false;
        entry.conflict = null;
        entry.note = { kind: "saved" };
        result = "saved";
      } else if (out.type === "conflict") {
        // Changed or deleted elsewhere since it was read: nothing was written.
        this.noteConflict(entry, out.diskHash ?? null, out.diskHash == null);
        result = "conflict";
      } else {
        entry.note = { kind: "refused", reason: out.reason };
        result = "refused";
      }
    } catch (e) {
      console.error("atlas: could not save the file", e);
      entry.note = { kind: "saveFailed" };
      result = "failed";
    }
    entry.saving = false;
    if (this.entries.get(entry.node) === entry) {
      const now = this.current(entry);
      // Typed during the save: the tab stays unsaved.
      if (now) this.setDirty(entry, isDirty(now.doc, entry.saved));
    }
    this.set({});
    return result;
  }

  /** A change on disk to an open file (Rust's `fileChangedOnDisk`). */
  async onDiskChange(change: DiskChange): Promise<void> {
    if (change.generation <= this.diskGeneration || change.node == null) return;
    // Changes in between were folded into this one (several in one render,
    // or while nothing listened): check every other open file on disk.
    const skipped = change.generation > this.diskGeneration + 1;
    this.diskGeneration = change.generation;
    if (skipped) void this.recheck(change.node);
    await this.onFileChange(change);
  }

  /** Compares each open file but `except` with the disk and acts on any change. */
  private async recheck(except: string): Promise<void> {
    for (const entry of [...this.entries.values()]) {
      if (entry.node === except || !entry.meta.hasText || entry.deleted) continue;
      let diskHash: string | null;
      try {
        diskHash = (await this.api.statFile(entry.node)).diskHash;
      } catch (e) {
        const code = (e as { error?: { code?: string } }).error?.code;
        if (code !== "notFound") continue;
        diskHash = null;
      }
      if (diskHash === entry.diskHash) continue;
      await this.onFileChange({ generation: this.diskGeneration, node: entry.node, diskHash, deleted: diskHash == null });
    }
  }

  private async onFileChange(change: DiskChange): Promise<void> {
    if (change.node == null) return;
    const entry = this.entries.get(change.node);
    if (!entry || !entry.meta.hasText) return;
    if (!change.deleted && change.diskHash != null && change.diskHash === entry.diskHash) return;
    if (entry.dirty || entry.saving) {
      this.noteConflict(entry, change.diskHash ?? null, change.deleted);
      this.set({});
      return;
    }
    if (change.deleted) {
      entry.deleted = true;
      entry.diskHash = null;
      entry.note = { kind: "deletedOnDisk" };
      // Nothing on disk: any text is unsaved, but the user has not edited
      // it; the tab stays clean until they type, and Save writes it back.
      this.set({});
      return;
    }
    await this.reload(entry.node, "reloaded");
  }

  private noteConflict(entry: Entry, diskHash: string | null, deleted: boolean): void {
    const conflict: DiskConflict = { diskHash, deleted, diskText: null };
    entry.conflict = conflict;
    entry.note = null;
    if (deleted) return;
    void this.api
      .readFile(entry.node)
      .then((frame) => {
        if (entry.conflict !== conflict) return;
        entry.conflict = { ...conflict, diskHash: frame.meta.diskHash, diskText: frame.text };
        this.set({});
      })
      .catch((e: unknown) => console.error("atlas: could not read the file on disk", e));
  }

  /**
   * Replaces the document with the text on disk in one transaction, so one
   * undo brings the user's text back. Keeps the scroll position.
   */
  async reload(node: string, note: "reloaded" | null = null): Promise<boolean> {
    const entry = this.entries.get(node);
    if (!entry) return false;
    let frame: FileFrame;
    try {
      frame = await this.api.readFile(node);
    } catch (e) {
      console.error("atlas: could not read the file", e);
      return false;
    }
    if (this.entries.get(node) !== entry || frame.text == null) return false;
    entry.meta = frame.meta;
    entry.diskHash = frame.meta.diskHash;
    entry.deleted = false;
    entry.conflict = null;
    entry.note = note ? { kind: note } : null;
    const editable = frame.meta.readOnly == null;
    if (editable !== entry.editable) {
      // It crossed a read-only limit (or came back under it): a new view.
      entry.editable = editable;
      entry.state = null;
      entry.text = frame.text;
      entry.saved = null;
      entry.version += 1;
      if (this.isShown(entry)) this.display(entry, null);
      this.setDirty(entry, false);
    } else {
      const state = this.current(entry) ?? this.stateOf(entry);
      if (!state) return false;
      const tr = state.update({
        changes: { from: 0, to: state.doc.length, insert: frame.text },
        userEvent: "reload",
        scrollIntoView: false,
      });
      if (this.isShown(entry) && this.view) {
        const top = this.view.scrollDOM.scrollTop;
        // The update listener sees this change: dirty follows from `saved`.
        entry.saved = tr.state.doc;
        this.view.dispatch(tr);
        this.view.scrollDOM.scrollTop = top;
      } else {
        entry.state = tr.state;
        entry.saved = tr.state.doc;
        entry.version += 1;
        this.setDirty(entry, false);
      }
    }
    entry.spans = null;
    this.snap = { ...this.snap, comparing: this.snap.active === node ? false : this.snap.comparing };
    if (this.snap.active === node) this.snap = { ...this.snap, meta: entry.meta };
    this.set({});
    if (!entry.noHighlight) this.scheduleHighlight(entry);
    return true;
  }

  /**
   * Keep mine: go on editing the user's text. The next save overwrites the
   * change on disk on purpose (it carries the hash on disk now); a deleted
   * file is written again.
   */
  keepMine(node: string): void {
    const entry = this.entries.get(node);
    const c = entry?.conflict;
    if (!entry || !c) return;
    entry.diskHash = c.diskHash;
    entry.deleted = c.deleted;
    entry.saved = c.deleted || c.diskText == null ? null : Text.of(c.diskText.split("\n"));
    entry.conflict = null;
    this.snap = { ...this.snap, comparing: false };
    const state = this.current(entry);
    if (state) this.setDirty(entry, isDirty(state.doc, entry.saved));
    this.set({});
  }

  /** Shows the active file beside the text on disk (Compare). */
  compare(open: boolean): void {
    const entry = this.active();
    if (open && !entry?.conflict) return;
    this.set({ comparing: open });
  }

  /**
   * Edits made in the compare view, applied to the file's own state as one
   * transaction, so the tab keeps one undo history.
   */
  applyCompareEdits(node: string, base: string, changes: import("@codemirror/state").ChangeSet): void {
    const entry = this.entries.get(node);
    if (!entry || changes.empty) return;
    const state = this.current(entry);
    // Only onto the text Compare started from: after a Reload they are dropped.
    if (!state || changes.length !== state.doc.length || state.doc.toString() !== base) return;
    const tr = state.update({ changes, userEvent: "input.compare" });
    if (this.isShown(entry) && this.view) {
      this.view.dispatch(tr);
    } else {
      entry.state = tr.state;
      entry.version += 1;
      this.setDirty(entry, isDirty(tr.state.doc, entry.saved));
    }
  }

  /** The active file's document now (for the compare view). */
  activeText(): string | null {
    const entry = this.active();
    return entry ? (this.current(entry)?.doc.toString() ?? null) : null;
  }

  /** Answers the close-tab question. */
  async answerCloseTab(answer: "save" | "discard" | "cancel"): Promise<void> {
    const p = this.snap.prompt;
    if (p?.kind !== "closeTab") return;
    this.set({ prompt: null });
    if (answer === "cancel") return;
    if (answer === "save" && (await this.save(p.node)) !== "saved") return;
    this.close(p.node);
  }

  /** Files with unsaved edits, in tab order. */
  unsaved(): OpenTab[] {
    return this.snap.tabs.filter((t) => this.entries.get(t.node)?.dirty);
  }

  /**
   * The window was asked to close (Rust's `closeRequested`). With unsaved
   * edits the user is asked; with none (Rust's list was stale) the window
   * may close.
   */
  /**
   * Rust's `closeRequest` counter. The first value seen is the baseline
   * (a request this page answered before a reload), unless Rust still lists
   * unsaved files, when the request may still wait: ask.
   */
  observeCloseRequest(n: number, rustUnsaved: readonly string[]): void {
    const first = this.closeSeen == null;
    if (!first && n <= (this.closeSeen ?? 0)) return;
    this.closeSeen = n;
    if (first && (n === 0 || rustUnsaved.length === 0)) return;
    this.onCloseRequested();
  }

  onCloseRequested(): void {
    const unsaved = this.unsaved();
    if (unsaved.length === 0) {
      void this.unsavedSync
        .then(() => this.api.confirmClose(false))
        .catch((e: unknown) => console.error("atlas: could not close", e));
      return;
    }
    this.set({ prompt: { kind: "closeWindow", names: unsaved.map((t) => t.name) } });
  }

  /** Answers the close-window question. Save all closes only when every save worked. */
  async answerCloseWindow(answer: "saveAll" | "discardAll" | "cancel"): Promise<void> {
    if (this.snap.prompt?.kind !== "closeWindow") return;
    this.set({ prompt: null });
    if (answer === "cancel") return;
    try {
      if (answer === "discardAll") {
        await this.api.confirmClose(true);
        return;
      }
      for (const tab of this.unsaved()) {
        if ((await this.save(tab.node)) !== "saved") {
          this.activate(tab.node);
          return;
        }
      }
      // Rust must hear every cleared flag before the answer.
      await this.unsavedSync;
      await this.api.confirmClose(false);
    } catch (e) {
      console.error("atlas: could not close the window", e);
    }
  }

  /**
   * Rust's unsaved list (`unsavedChanged`, or the snapshot after a reload of
   * the page): a node this page has no edits for is cleared.
   */
  reconcileUnsaved(listed: readonly string[]): void {
    for (const node of listed) {
      if (this.entries.get(node)?.dirty) continue;
      this.syncUnsaved(node, false);
    }
  }

  /** Test helper: the text of an open file, from the editor or the kept text. */
  textOf(node: string): string | null {
    const entry = this.entries.get(node);
    if (!entry) return null;
    const state = this.current(entry);
    return state ? state.doc.toString() : entry.text;
  }

  /** Test helper: how many open files hold a full editor state. */
  fullStates(): number {
    return [...this.entries.values()].filter((e) => e.state).length;
  }
}

function newEntry(node: string, frame: FileFrame): Entry {
  return {
    node,
    meta: frame.meta,
    text: frame.text,
    state: null,
    spans: null,
    scrollTop: 0,
    editable: frame.meta.hasText && frame.meta.readOnly == null,
    saved: null,
    diskHash: frame.meta.diskHash,
    deleted: false,
    dirty: false,
    saving: false,
    conflict: null,
    note: null,
    version: 0,
    noHighlight: false,
    timer: null,
  };
}

/** The page's session, on the real API. */
export const codeSession = new CodeSession(realApi);
