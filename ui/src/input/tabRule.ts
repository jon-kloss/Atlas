// Which key presses at the input surface the map takes, and which keep their
// browser meaning (#132). Pure and duck-typed so Node can test it.
//
// Tab: the first Tab on the surface (or with nothing focused) puts the
// keyboard focus on a building, so it goes to the map and the browser does
// not move focus. A Tab while a building has the focus, or right after a Tab
// the map took, is the browser's: focus moves on to the first panel. So a map
// with nothing to focus never traps the keyboard. Shift+Tab is always the
// browser's: from the first panel it comes back to the surface.

import { Key } from "./message.ts";

export interface KeyMods {
  shiftKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/**
 * Whether a Tab press at the surface goes to the map. `mapFocused`: a
 * building has the keyboard focus; `tabTaken`: the map took the previous
 * key press, and it was a Tab.
 */
export function mapTakesTab(e: KeyMods, mapFocused: boolean, tabTaken: boolean): boolean {
  if (e.shiftKey || e.ctrlKey || e.altKey || e.metaKey) return false;
  return !mapFocused && !tabTaken;
}

/**
 * Whether a key the map takes must also lose its browser default: Backspace
 * and Alt+Left or Alt+Right would make the webview navigate its history,
 * and a Tab the map takes must not move focus.
 */
export function stopsDefault(key: number, e: KeyMods): boolean {
  if (key === Key.backspace || key === Key.tab) return true;
  const altOnly = e.altKey && !e.shiftKey && !e.ctrlKey && !e.metaKey;
  return altOnly && (key === Key.left || key === Key.right);
}
