// The first-view rule (#367; decision 0040 item 3; research 3.4 and 3.5):
// the first time a repository opens, the map is at its coarsest level under
// the Structure lens, so it shows district names and whatever marks belong
// to the first view, and holds back floors, lens numbers, risk markers and
// cycle marks until the user changes lens or zoom. A default, not a mode:
// nothing is locked.
//
// What the map can show for the first view today is read through
// `FIRST_VIEW_MARKS`, the one seam for marks that are not in the app yet.
// Pure, so Node's test runner loads it.

import type { LensId } from "../api/bindings.ts";

/**
 * Marks of the first view and whether the map draws them in this build.
 * - `districtNames`: district labels (in the map since M1).
 * - `highways`: highways between districts. Waiting for #454.
 * - `landmarkLabels`: labels on the top landmarks at every level. Waiting
 *   for story 11 (hub badges and landmark labels).
 * - `purposeLines`: a district's purpose line under its name on the map.
 *   Not planned in M2; the briefing's parts row shows them meanwhile.
 * - `docks`, `beacons`: M3 (decision 0040, m2-interface "not covered").
 */
export const FIRST_VIEW_MARKS = {
  districtNames: true,
  highways: false,
  landmarkLabels: false,
  purposeLines: false,
  docks: false,
  beacons: false,
} as const;

/**
 * The first view is the app's default view: the Structure lens (lens
 * numbers wait for another lens) and the whole city framed at the
 * repository's opening level (floors wait for a closer zoom). Rust opens
 * every repository that way, so the rule asks nothing of the map: it never
 * changes a lens, theme or camera the user chose (orchestrator sign-off,
 * #367). What it adds is in `FIRST_VIEW_MARKS` as each mark lands, and the
 * briefing beside the map.
 */
export const FIRST_VIEW_LENS: LensId = "structure";

/** Whether the map is in the first view's lens now (the briefing says so only then). */
export function inFirstViewLens(lens: LensId): boolean {
  return lens === FIRST_VIEW_LENS;
}
