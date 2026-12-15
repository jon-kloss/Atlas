// Opening the Code tab at a line from the search box (#521): Enter on a text
// hit selects it, flies there, and asks the inspector for the code at the
// hit's first matched line. Only the overlay layout has the inspector in the
// same page. The docked layout's inspector is another webview, and the
// session state in Rust has no field to carry the request there yet: docked,
// Enter selects the hit only.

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

const listeners = new Set<(r: CodeRequest) => void>();

/** Asks this page's inspector, if it has one, to show the code. */
export function requestCode(r: CodeRequest): void {
  for (const l of [...listeners]) l(r);
}

/** Calls `fn` on every request; returns the unsubscribe. */
export function onCodeRequest(fn: (r: CodeRequest) => void): () => void {
  listeners.add(fn);
  return () => void listeners.delete(fn);
}

/** The file name at the end of a path. */
export function baseName(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i >= 0 ? path.slice(i + 1) : path;
}
