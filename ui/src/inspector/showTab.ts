// Switching the inspector to its Connections tab from elsewhere (#448): the
// Overview's "show all" calls `showConnectionsTab()`. The inspector listens
// while it is open; nothing happens when it is not.

export const CONNECTIONS_TAB = "connections";

const listeners = new Set<() => void>();

/** Opens the Connections tab of the open inspector. */
export function showConnectionsTab(): void {
  for (const l of [...listeners]) l();
}

/** Calls `fn` on every `showConnectionsTab()`; returns the unsubscribe. */
export function onShowConnectionsTab(fn: () => void): () => void {
  listeners.add(fn);
  return () => void listeners.delete(fn);
}
