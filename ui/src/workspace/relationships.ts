import type { LinkRow } from "../api/frame.ts";
import type { City } from "./geometry.ts";

export function fileLookup(city?: City) {
  const byPath = new Map(city?.blocks.map((file) => [file.path, file.id]));
  return (item: { id: string; path?: string | null } | null | undefined) =>
    item && city?.byId.has(item.id) ? item.id : item?.path ? byPath.get(item.path) : undefined;
}

export function connectedFiles(
  rows: readonly LinkRow[],
  find: ReturnType<typeof fileLookup>,
  selected: string,
  includePossible: boolean,
) {
  const incoming = new Set<string>();
  const outgoing = new Set<string>();
  for (const row of rows) {
    if (!row.direction || row.edgeKind === "changesWith") continue;
    if (!includePossible && row.confidence === "possible") continue;
    const id = find(row);
    if (id && id !== selected) (row.direction === "in" ? incoming : outgoing).add(id);
  }
  return { incoming, outgoing };
}
