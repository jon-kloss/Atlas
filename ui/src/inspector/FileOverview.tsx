// The Overview tab of a file (#138): what Atlas knows about it in M1. Rows
// for later milestones (summary, imports, used by, risk markers) are not here.

import { useEffect, useState } from "react";
import { api, type FileOverview as FileData, type SymbolRow } from "../api/client.ts";
import { inspectorStrings as t } from "../strings.ts";
import { EdgeRows } from "./overview/EdgeRows.tsx";
import { useConnections } from "./overview/useConnections.ts";
import { SymbolList } from "./SymbolList.tsx";
import {
  formatBytes,
  formatCount,
  kindOfFileLabel,
  lensLine,
  symbolRowsOf,
} from "./overview.ts";

export function FileOverview({ data, onShowAll }: { data: FileData; onShowAll?: () => void }) {
  const id = data.node.id;
  const connections = useConnections(data.node);
  const [all, setAll] = useState<{ data: FileData; rows: SymbolRow[] } | null>(null);
  const partial = data.symbolsTotal > data.symbols.length;

  // A file with more symbols than the answer carries: fetch them all.
  useEffect(() => {
    if (!partial) return;
    let live = true;
    api
      .listSymbols(id)
      .then((frame) => {
        if (live) setAll({ data, rows: symbolRowsOf(frame) });
      })
      .catch((e: unknown) => console.error("atlas: could not load the symbols", e));
    return () => {
      live = false;
    };
  }, [id, partial, data]);

  const rows = partial && all?.data === data ? all.rows : data.symbols;
  const lenses = data.lensValues
    .map((v) => ({ lens: v.lens, text: lensLine(v, data.kindOfFile) }))
    .filter((x): x is { lens: "structure" | "size"; text: string } => x.text != null);

  return (
    <div className="overview">
      <dl className="overview-facts" aria-label={t.metricsLabel}>
        <dt>{t.rowKind}</dt>
        <dd>{kindOfFileLabel(data.kindOfFile)}</dd>
        {data.language != null && (
          <>
            <dt>{t.rowLanguage}</dt>
            <dd>{data.language}</dd>
          </>
        )}
        {data.lines != null && (
          <>
            <dt>{t.rowLines}</dt>
            <dd>{formatCount(data.lines)}</dd>
          </>
        )}
        {data.bytes != null && (
          <>
            <dt>{t.rowSize}</dt>
            <dd>{formatBytes(data.bytes)}</dd>
          </>
        )}
        <dt>{t.rowPlot}</dt>
        <dd>{t.plotSize(data.plotCells)}</dd>
      </dl>
      {data.badges.length > 0 && (
        <ul className="overview-badges" aria-label={t.badgesLabel}>
          {data.badges.map((b) => (
            <li key={b} className="badge">
              {t.badge[b]}
            </li>
          ))}
        </ul>
      )}
      {lenses.length > 0 && (
        <dl className="overview-facts" aria-label={t.lensesLabel}>
          {lenses.map((l) => (
            <div key={l.lens} className="overview-fact-row">
              <dt>{t.lensName[l.lens]}</dt>
              <dd>{l.text}</dd>
            </div>
          ))}
        </dl>
      )}
      <EdgeRows section="imports" title={t.importsTitle} state={connections} onShowAll={onShowAll} />
      <EdgeRows section="usedBy" title={t.usedByTitle} state={connections} onShowAll={onShowAll} />
      <section className="overview-symbols" aria-label={t.symbolsLabel}>
        <h3>{t.symbolsTitle(formatCount(data.symbolsTotal))}</h3>
        {data.symbolsTotal === 0 ? (
          <p className="quiet">{t.symbolsNone}</p>
        ) : (
          <SymbolList key={id} rows={rows} />
        )}
      </section>
    </div>
  );
}
