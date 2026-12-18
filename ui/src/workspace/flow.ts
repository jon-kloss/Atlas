import type { LinksFrame } from "../api/frame";
import type { PathDirection } from "../api/bindings";
import { blocks as t } from "../strings/blocks.ts";

export function pathDescription(direction: PathDirection, count: number) {
  if (!count || direction === "none") return t.noPath;
  return t.path(direction === "toFrom", count);
}

export function flowAnswer({ rows, meta }: LinksFrame) {
  const { summary } = meta;
  if (summary.query !== "paths" || meta.total > rows.length ||
      (summary.direction !== "none" && !rows.length))
    return { title: t.failedPath, items: [] };
  const items = rows.filter((s) => s.group === rows[0]?.group).sort((a, b) => a.count - b.count);
  return { title: pathDescription(summary.direction, items.length), items };
}

export const pageSize = 8;
