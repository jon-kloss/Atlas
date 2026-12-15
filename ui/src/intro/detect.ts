// Which introduction a page event or state reaches (#368). Pure: the
// registry in, ids out.

import type { Snapshot } from "../api/bindings.ts";
import type { IntroDef } from "./registry.ts";

/** The first introduction (in registry order) whose `touch` selector contains `target`. */
export function touched(defs: readonly IntroDef[], target: Element | null, seen: ReadonlySet<string>): string | null {
  if (target == null) return null;
  for (const d of defs) {
    if (d.trigger.kind !== "touch" || seen.has(d.id)) continue;
    if (target.closest(d.trigger.selector) != null) return d.id;
  }
  return null;
}

/** Every unseen introduction whose `appear` selector matches something in `root`, in registry order. */
export function appeared(defs: readonly IntroDef[], root: ParentNode, seen: ReadonlySet<string>): string[] {
  return defs
    .filter((d) => d.trigger.kind === "appear" && !seen.has(d.id) && root.querySelector(d.trigger.selector) != null)
    .map((d) => d.id);
}

/** Every unseen introduction whose `state` test holds for `snapshot`, in registry order. */
export function stated(defs: readonly IntroDef[], snapshot: Snapshot, seen: ReadonlySet<string>): string[] {
  return defs
    .filter((d) => d.trigger.kind === "state" && !seen.has(d.id) && d.trigger.when(snapshot))
    .map((d) => d.id);
}

/**
 * The introductions that became true since `before`, first in registry
 * order. An introduction that was already true (the state or element was
 * there before the user acted, or while another card was open) does not
 * count: it shows when its condition comes about again, never in a row
 * after another card.
 */
export function arrivals(defs: readonly IntroDef[], before: ReadonlySet<string>, now: readonly string[]): string | null {
  const fresh = new Set(now.filter((id) => !before.has(id)));
  return defs.find((d) => fresh.has(d.id))?.id ?? null;
}
