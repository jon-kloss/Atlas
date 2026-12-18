// Unused (#509, story 27, SDD 6.5): files and symbols nothing depends on,
// with the "possibly unused" group apart (only Possible connections point at
// those), the provisional note, and what is left out (QUESTIONS 45). Choosing
// a row selects it on the map. Nothing is lit.

import { useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import type { LinkRow, LinksFrame } from "../api/frame";
import { useLinks } from "../state/selectors";
import { unusedTool as text } from "../strings/cycles";
import { exporting } from "../strings";
import { LinksNote, failureText, notePhase, number } from "./common";
import { LIST_ROWS, unusedOf, unusedTable } from "./cycles";
import { ExportButton } from "../components/ExportButton";

type Answer =
  | { status: "loading"; frame: LinksFrame | null }
  | { status: "ok"; frame: LinksFrame }
  | { status: "error"; message: string };

function select(id: string) {
  void api.select(id).catch((e: unknown) => console.warn("atlas: could not select the node", e));
}

export function UnusedTool() {
  const links = useLinks();
  const [answer, setAnswer] = useState<Answer>({ status: "loading", frame: null });
  const asked = useRef(0);

  useEffect(
    () => () => {
      asked.current += 1;
    },
    [],
  );

  useEffect(() => {
    const n = ++asked.current;
    setAnswer((a) => ({ status: "loading", frame: a.status === "error" ? null : a.frame }));
    // Always with the Possible ones: they are their own group.
    api.listUnused(true).then(
      (frame) => {
        if (n === asked.current) setAnswer({ status: "ok", frame });
      },
      (e: unknown) => {
        if (n === asked.current) setAnswer({ status: "error", message: failureText(e, text.noRepository, text.failed) });
      },
    );
  }, [links.generation]);

  const frame = answer.status === "error" ? null : answer.frame;
  const lists = frame ? unusedOf(frame) : null;
  return (
    <section className="tool-unused" aria-labelledby="tool-unused-title">
      <h3 id="tool-unused-title" className="tool-title">
        {text.name}
      </h3>
      <p className="quiet">{text.hint}</p>
      <p className="quiet tool-note" data-testid="unused-provisional">
        <strong>{text.provisional}.</strong> {lists?.note || text.provisionalWhy}
      </p>
      <p className="quiet tool-note" data-testid="unused-left-out">
        {lists?.note ? text.leftOut : text.leftOutAll}
      </p>
      <LinksNote phase={notePhase(links.phase, (frame?.rows.length ?? 0) > 0)} off={text.linksOff} updating={text.linksUpdating} testId="unused-links" />
      {answer.status === "error" ? (
        <p role="alert">{answer.message}</p>
      ) : !lists || !frame ? (
        <p className="quiet" aria-live="polite">
          {text.loading}
        </p>
      ) : (
        <div aria-busy={answer.status === "loading"} data-testid="unused-answer">
          <p className="blast-summary" aria-live="polite" aria-atomic="true" data-testid="unused-summary">
            {lists.counts.files + lists.counts.symbols === 0
              ? lists.counts.possibly > 0
                ? text.onlyPossibly
                : text.none
              : `${text.summary(number.format(lists.counts.files), lists.counts.files, number.format(lists.counts.symbols), lists.counts.symbols)}.`}
          </p>
          <UnusedGroup title={text.filesTitle} total={lists.counts.files} rows={lists.files} id="unused-files" ready={answer.status === "ok"} />
          <UnusedGroup title={text.symbolsTitle} total={lists.counts.symbols} rows={lists.symbols} id="unused-symbols" ready={answer.status === "ok"} />
          <UnusedGroup
            ready={answer.status === "ok"}
            title={text.possiblyTitle}
            total={lists.counts.possibly}
            hint={text.possiblyHint}
            rows={lists.possibly}
            id="unused-possibly"
          />
          {frame.meta.total > frame.rows.length && (
            <p className="quiet tool-note" data-testid="unused-cut">
              {text.cut(number.format(frame.rows.length), number.format(frame.meta.total))}
            </p>
          )}
        </div>
      )}
    </section>
  );
}

function UnusedGroup({ title: heading, total, hint, rows, id, ready }: {
  title: (count: string) => string;
  total: number;
  hint?: string;
  rows: LinkRow[];
  id: string;
  ready: boolean;
}) {
  const [all, setAll] = useState(false);
  if (rows.length === 0) return null;
  const title = heading(number.format(total));
  return (
    <div className="unused-group" data-testid={id}>
      <h4 className="tool-subtitle">{title}</h4>
      {hint && <p className="quiet tool-note">{hint}</p>}
      {ready && <ExportButton listLabel={title} table={() => unusedTable(id, rows)}
        note={rows.length < total ? exporting.limited : null} />}
      <ul className="file-list" aria-label={title}>
        {(all ? rows : rows.slice(0, LIST_ROWS)).map((r) => (
          <li key={r.id}>
            <button type="button" className="row-button file-row" aria-label={text.select(r.path || r.name)} onClick={() => select(r.id)}>
              <span className="file-name">{r.name}</span>
              <span className="file-path quiet">
                {r.path}
                {r.kind === "symbol" ? ` · ${text.atLine(r.line)}` : r.count > 0 ? ` · ${text.lines(number.format(r.count))}` : ""}
              </span>
            </button>
          </li>
        ))}
      </ul>
      {!all && rows.length > LIST_ROWS && (
        <button type="button" className="row-button show-all" onClick={() => setAll(true)}>
          {text.showAll(rows.length - LIST_ROWS)}
        </button>
      )}
    </div>
  );
}
