import { api, type LensId, type Theme } from "../api/client.ts";

export type BlockMetric = { height: number; color: string; landmark: boolean; hub: boolean };

// Geometry is always the Size selection. A lens samples those same ids, even
// if none of them would appear on that lens's top list.
export async function loadMetrics(
  lens: LensId,
  ids: string[],
  theme: Theme = "night",
): Promise<Map<string, BlockMetric>> {
  if (ids.length === 0) return new Map();
  const { rows } = await api.getBlockMetrics(ids, lens, theme);
  // get_block_metrics carries the scene's BuildingFlags in the existing row.
  return new Map(rows.map(({ id, value, name, flags }) => [id, {
    height: 0.2 + 4.8 * value, color: name,
    landmark: !!(flags & (1 << 5)), hub: !!(flags & (1 << 4)),
  }]));
}
