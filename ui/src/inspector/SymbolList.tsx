// The symbols of a file in source order (#138), methods indented under their
// class with a heavier rule between classes (SDD 4.1). A giant file has
// thousands, so only the rows in view are in the page. Each row is a button:
// it selects the symbol and flies to it.

import { useState } from "react";
import type { SymbolRow } from "../api/client.ts";
import { inspectorStrings as t } from "../strings.ts";
import { visibleWindow } from "../regions/status/status.ts";
import { goToNode } from "../regions/status/goto.ts";
import { formatCount, startsGroup } from "./overview.ts";

export const ROW_HEIGHT = 28;
const VIEWPORT = 320;
/** At or below this many rows every row is drawn. */
const PLAIN_LIMIT = 50;

function Row({ rows, i, style }: { rows: readonly SymbolRow[]; i: number; style?: React.CSSProperties }) {
  const row = rows[i];
  const kind = t.symbolKind[row.subkind as keyof typeof t.symbolKind] ?? row.subkind;
  return (
    <div role="listitem" style={style}>
      <button
        type="button"
        className={`symbol-row${startsGroup(rows, i) ? " is-group-start" : ""}`}
        style={{ paddingLeft: `calc(var(--space-4) + ${row.depth} * var(--space-6))` }}
        aria-label={t.symbolRowLabel(row.name, kind, formatCount(row.startLine))}
        data-testid="symbol-row"
        onClick={() =>
          void goToNode(row.id).catch((e: unknown) => console.error("atlas: could not go to the symbol", e))
        }
      >
        <span className="symbol-name">{row.name}</span>
        <span className="symbol-kind">{kind}</span>
        <span className="symbol-line">{t.symbolLine(formatCount(row.startLine))}</span>
      </button>
    </div>
  );
}

export function SymbolList({ rows }: { rows: readonly SymbolRow[] }) {
  const [scrollTop, setScrollTop] = useState(0);
  if (rows.length <= PLAIN_LIMIT) {
    return (
      <div className="symbol-list" role="list" aria-label={t.symbolsLabel}>
        {rows.map((r, i) => (
          <Row key={r.id} rows={rows} i={i} />
        ))}
      </div>
    );
  }
  const win = visibleWindow(rows.length, scrollTop, VIEWPORT, ROW_HEIGHT);
  return (
    <div
      className="symbol-list is-windowed"
      role="list"
      aria-label={t.symbolsLabel}
      style={{ height: VIEWPORT }}
      tabIndex={0}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      data-testid="symbol-list"
    >
      <div style={{ height: win.height, position: "relative" }}>
        {rows.slice(win.first, win.end).map((r, k) => (
          <Row
            key={r.id}
            rows={rows}
            i={win.first + k}
            style={{ position: "absolute", left: 0, right: 0, top: win.offset + k * ROW_HEIGHT, height: ROW_HEIGHT }}
          />
        ))}
      </div>
    </div>
  );
}
