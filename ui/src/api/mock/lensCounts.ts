// The Cycles and Unused lens legends' class counts, taken from the mock's
// own tool answers, so the legend, the tools and the file count agree (#587).

import type { LensInfo } from "../bindings.ts";
import type { LinksFrame } from "../frame.ts";

/** What the mock's tools say, in files. */
export interface ToolCounts {
  /** Files in the open scenario. */
  files: number;
  /** Files in any cycle: the sizes of the file rings the Cycles tool lists. */
  inCycle: number;
  /** Files the Unused tool lists as unused, and as possibly unused. */
  unused: number;
  possiblyUnused: number;
}

/** The counts from the answers of `listCycles(false)` and `listUnused(true)`. */
export function countsFromTools(files: number, cycles: LinksFrame, unused: LinksFrame): ToolCounts {
  const c = cycles.meta.summary;
  const u = unused.meta.summary;
  const sizes = c.query === "cycles" ? c.sizes : [];
  return {
    files,
    inCycle: Math.min(files, sizes.reduce((n, s) => n + s, 0)),
    unused: u.query === "unused" ? u.files : 0,
    possiblyUnused: u.query === "unused" ? u.possiblyUnusedFiles : 0,
  };
}

/**
 * Sets the class counts of the Cycles and Unused lenses from `counts`. A lens
 * whose connection class is empty (no connections yet) is left as it is.
 */
export function alignClassCounts(lenses: LensInfo[], counts: ToolCounts): void {
  for (const lens of lenses) {
    if (lens.scale.kind !== "classes") continue;
    const classes = lens.scale.classes;
    if (lens.id === "cycles" && classes.length === 2 && classes[1].files > 0) {
      classes[0].files = counts.files - counts.inCycle;
      classes[1].files = counts.inCycle;
    }
    if (lens.id === "unused" && classes.length === 3 && classes[1].files + classes[2].files > 0) {
      classes[0].files = counts.files - counts.unused - counts.possiblyUnused;
      classes[1].files = counts.possiblyUnused;
      classes[2].files = counts.unused;
    }
  }
}
