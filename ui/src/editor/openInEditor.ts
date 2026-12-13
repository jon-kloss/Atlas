// "Open in editor" (#146, SDD 13.2, 10): which selections can open, the
// Ctrl/Cmd+Enter key, and the one failure message. No React: Node's test
// runner loads this file directly.
//
// The page names a node and, from the code panel, a cursor position; Rust
// resolves the path (SDD 20), so no path is ever sent from here.

import type { NodeId, NodeRef } from "../api/bindings.ts";
import { editorStrings as t } from "../strings.ts";

/** A 1-based line and column (characters) in the open file. */
export interface CursorPlace {
  /** The file the cursor is in, when it is not the selection (the code panel). */
  node?: NodeId;
  line: number;
  column: number;
}

/** The part of the API client this module uses. */
export interface EditorApi {
  openInEditor(node: NodeId, line: number | null, column: number | null): Promise<void>;
}

/** Only a file or a symbol opens; a module or district does not. */
export function canOpenInEditor(node: Pick<NodeRef, "kind"> | null): boolean {
  return node != null && (node.kind === "file" || node.kind === "symbol");
}

/** Why the action is off for `node`, or `null` when it is on. */
export function disabledReason(node: Pick<NodeRef, "kind"> | null): string | null {
  if (node == null) return t.disabledNothing;
  return canOpenInEditor(node) ? null : t.disabledKind;
}

/** The key event fields that matter. */
export interface KeyFields {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  repeat?: boolean;
}

/**
 * Ctrl+Enter or Cmd+Enter. Plain Enter is the map's "up and into" and never
 * opens; Alt and Shift with it are other chords. A held key does not repeat
 * the launch.
 */
export function isOpenKey(e: KeyFields): boolean {
  return (
    e.key === "Enter" &&
    (e.ctrlKey || e.metaKey) &&
    !(e.ctrlKey && e.metaKey) &&
    !e.altKey &&
    !e.shiftKey &&
    e.repeat !== true
  );
}

type Listener = () => void;

/** The failure message shown in the status area, until dismissed. */
let notice: string | null = null;
const listeners = new Set<Listener>();

export const editorNotice = {
  get: (): string | null => notice,
  set(message: string | null) {
    if (message === notice) return;
    notice = message;
    for (const l of [...listeners]) l();
  },
  subscribe(l: Listener): () => void {
    listeners.add(l);
    return () => void listeners.delete(l);
  },
};

/** The code panel's cursor, when its editor has the focus (#143 registers). */
let cursorProvider: (() => CursorPlace | null) | null = null;

/** Registers the code panel's cursor; returns the call that removes it. */
export function registerCursorProvider(provider: () => CursorPlace | null): () => void {
  cursorProvider = provider;
  return () => {
    if (cursorProvider === provider) cursorProvider = null;
  };
}

/** The cursor to open at, or `null` when no code editor has the focus. */
export function currentCursor(): CursorPlace | null {
  return cursorProvider?.() ?? null;
}

function messageOf(e: unknown): string {
  const m = (e as { error?: { message?: unknown } } | null)?.error?.message;
  return typeof m === "string" && m !== "" ? m : t.failed;
}

/**
 * Opens `node`, at `place` when given. A failure sets the notice and
 * resolves false; nothing throws, since a key handler calls this.
 */
export async function openNode(
  api: EditorApi,
  node: Pick<NodeRef, "id" | "kind"> | null,
  place: CursorPlace | null = null,
): Promise<boolean> {
  if (!canOpenInEditor(node) || node == null) return false;
  editorNotice.set(null);
  try {
    await api.openInEditor(node.id, place?.line ?? null, place?.column ?? null);
    return true;
  } catch (e) {
    editorNotice.set(messageOf(e));
    return false;
  }
}
