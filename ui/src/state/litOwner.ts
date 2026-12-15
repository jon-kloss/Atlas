// The owner rule of the lit set (#518), pure so Node can test it. See litSet.ts.

import type { Highlight } from "../api/bindings.ts";

/** May a writer that last lit `label` clear `current`? Nothing lit is nothing to protect. */
export function stillOwns(current: Pick<Highlight, "label"> | null | undefined, label: string | null): boolean {
  return label != null && (current == null || current.label === label);
}
