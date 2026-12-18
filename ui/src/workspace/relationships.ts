import type { Confidence } from "../api/bindings.ts";
import type { LinkRow } from "../api/frame.ts";
import type { City } from "./geometry.ts";

export const strength: Record<Confidence, number> = { possible: 0, likely: 1, resolved: 2, exact: 3 };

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
  const incomingConfidence = new Map<string, Confidence>();
  const outgoingConfidence = new Map<string, Confidence>();
  for (const row of rows) {
    if (!row.direction || !row.confidence || row.edgeKind === "changesWith") continue;
    if (!includePossible && row.confidence === "possible") continue;
    const id = find(row);
    if (!id || id === selected) continue;
    const map = row.direction === "in" ? incomingConfidence : outgoingConfidence;
    const previous = map.get(id);
    if (!previous || strength[row.confidence] > strength[previous]) map.set(id, row.confidence);
  }
  return {
    incoming: new Set(incomingConfidence.keys()), outgoing: new Set(outgoingConfidence.keys()),
    incomingConfidence, outgoingConfidence,
  };
}
