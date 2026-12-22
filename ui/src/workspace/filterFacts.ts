import { api, type LensId, type Theme } from "../api/client.ts";

/** A lens's original height measure and, separately, its categorical label.
 * A missing value is unknown even for negated comparisons. */
export type FilterFact = { value: number | null; category: string | null };

export async function loadFilterFacts(
  ids: string[],
  lens: LensId,
  theme: Theme,
): Promise<Map<string, FilterFact>> {
  const facts = new Map<string, FilterFact>();
  if (!ids.length) return facts;
  // Same bounded selection as the map. A ranked list from a different lens
  // would silently omit files outside that lens's top results.
  const { rows, meta } = await api.getBlockMetrics(ids, lens, theme, true);
  if (!meta.valueUnit || meta.valueUnit === "normalised height") throw new Error("Lens measurements are unavailable.");
  for (const { id, value, name, flags } of rows) {
    facts.set(id, {
      value: (flags & 1) && Number.isFinite(value) ? value : null,
      category: name || null,
    });
  }
  return facts;
}
