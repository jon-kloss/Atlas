// Opening the Code tab at a line from the search box (#521): Enter on a text
// hit selects it, flies there, and asks the inspector for the code at the
// hit's first matched line. The overlay layout has the inspector in the same
// page; the docked layout has it in another webview of the same origin,
// reached with a BroadcastChannel where the webview has one.

import type { NodeId } from "../api/bindings.ts";

export interface CodeRequest {
  /** The node the search selected: the request applies while it is the selection. */
  selection: NodeId;
  /** The file to open, its name and path. */
  file: NodeId;
  name: string;
  path: string;
  /** 1-based. */
  line: number;
}

const CHANNEL = "atlas-code-request";
const listeners = new Set<(r: CodeRequest) => void>();
let channel: BroadcastChannel | null | undefined;

function shared(): BroadcastChannel | null {
  if (channel !== undefined) return channel;
  channel = typeof BroadcastChannel === "function" ? new BroadcastChannel(CHANNEL) : null;
  channel?.addEventListener("message", (e: MessageEvent) => {
    if (isRequest(e.data)) for (const l of [...listeners]) l(e.data);
  });
  return channel;
}

function isRequest(v: unknown): v is CodeRequest {
  const r = v as Partial<CodeRequest> | null;
  return (
    r != null &&
    typeof r.selection === "string" &&
    typeof r.file === "string" &&
    typeof r.name === "string" &&
    typeof r.path === "string" &&
    typeof r.line === "number" &&
    Number.isInteger(r.line) &&
    r.line >= 1
  );
}

/** Asks every inspector (this page's and the other webviews') to show the code. */
export function requestCode(r: CodeRequest): void {
  for (const l of [...listeners]) l(r);
  // A channel never hears its own messages: the other webviews only.
  shared()?.postMessage(r);
}

/** Calls `fn` on every request; returns the unsubscribe. */
export function onCodeRequest(fn: (r: CodeRequest) => void): () => void {
  shared();
  listeners.add(fn);
  return () => void listeners.delete(fn);
}

/** The file name at the end of a path. */
export function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i >= 0 ? path.slice(i + 1) : path;
}
