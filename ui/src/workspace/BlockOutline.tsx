import { useMemo, useState } from "react";
import { blocks as t } from "../strings/blocks";
import type { Block } from "./geometry";
import type { BlockMetric } from "./metrics";

type Column = keyof typeof t.outlineColumns;

// The outline uses the same file set as the blocks. Display the actual
// line count alongside the relative height, which can be logarithmic.
export function BlockOutline({ files, metrics, incoming, outgoing, heightMeans, pick }: {
  files: Block[];
  metrics?: Map<string, BlockMetric>;
  incoming?: Set<string>;
  outgoing?: Set<string>;
  heightMeans?: string;
  pick: (id: string) => void;
}) {
  const [order, sort] = useState<{ column: Column; descending: boolean }>({ column: "path", descending: false });
  const [limit, setLimit] = useState(80);
  const sorted = useMemo(() => {
    const { column, descending } = order;
    const value = (b: Block) => column === "lines" ? b.value : metrics?.get(b.id)?.height ?? 0;
    return [...files].sort((a, b) => {
      const difference = column === "path" ? a.path.localeCompare(b.path) : value(a) - value(b);
      return descending ? -difference : difference;
    });
  }, [files, metrics, order]);
  return <>
    <table className="bw-outline">
      <caption>{heightMeans} {t.relativeHeight}</caption>
      <thead><tr>
        {(Object.keys(t.outlineColumns) as Column[]).map((column) => (
          <th key={column} scope="col" aria-sort={order.column !== column ? "none" : order.descending ? "descending" : "ascending"}>
            <button onClick={() => sort({ column, descending: column === order.column ? !order.descending : column !== "path" })}>
              {t.outlineColumns[column]}{column === order.column && (order.descending ? " ↓" : " ↑")}
            </button>
          </th>
        ))}
      </tr></thead>
      <tbody>{sorted.slice(0, limit).map((file) => {
        const height = metrics?.get(file.id)?.height;
        return <tr key={file.id}>
          <th scope="row">
            <button onClick={() => pick(file.id)}>
              {file.path}
              {incoming?.has(file.id) && <small>{t.usesSelected}</small>}
              {outgoing?.has(file.id) && <small>{t.usedBySelected}</small>}
            </button>
          </th>
          <td>{file.value.toLocaleString("en-US")}</td>
          <td>{height === undefined ? "–" : Math.round((height - 0.2) / 4.8 * 100) + "%"}</td>
        </tr>;
      })}</tbody>
    </table>
    {files.length > limit && <button onClick={() => setLimit(limit + 80)}>{t.more(files.length - limit)}</button>}
  </>;
}
