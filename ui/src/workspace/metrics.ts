import { api, type LensId, type Theme } from "../api/client.ts";

export type BlockMetric = { height: number; color: string };

// Geometry is always the Size selection. A lens samples those same ids, even
// if none of them would appear on that lens's top list.
export async function loadMetrics(
  lens: LensId,
  ids: string[],
  theme: Theme = "night",
): Promise<Map<string, BlockMetric>> {
  if (ids.length === 0) return new Map();
  const { rows } = await api.getBlockMetrics(ids, lens, theme);
  return new Map(rows.map(({ id, value, name }) => [id, { height: 0.2 + 4.8 * value, color: name }]));
}
