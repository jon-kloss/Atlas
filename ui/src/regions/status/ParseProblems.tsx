// The list of files that parsed with errors (#136, SDD 17.3 "Parse
// problems": "The list names each file"). It can hold tens of thousands of
// rows, so it arrives as a binary node list and only the rows in view are
// drawn. A row selects its file and takes the map there.

import { useEffect, useRef, useState } from "react";
import { api, type NodeListFrame } from "../../api/client.ts";
import { ExportButton } from "../../components/ExportButton";
import { exporting, statusStrings as t } from "../../strings.ts";
import { formatCount, visibleWindow } from "./status.ts";
import { goToNode } from "./goto.ts";

export const ROW_HEIGHT = 28;
const VIEWPORT = 280;

interface Props {
  /** The count in the status area: the list is fetched again when it moves. */
  count: number;
  /** Moves when a change on disk touched files: fetch again. */
  generation: number;
  onClose: () => void;
}

export function ParseProblems({ count, generation, onClose }: Props) {
  const [answer, setAnswer] = useState<{ list: NodeListFrame; count: number; generation: number } | null>(null);
  const list = answer?.list ?? null;
  const [failed, setFailed] = useState(false);
  const [scrollTop, setScrollTop] = useState(0);
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let live = true;
    api
      .listParseProblems()
      .then((l) => {
        if (live) {
          setAnswer({ list: l, count, generation });
          setFailed(false);
        }
      })
      .catch((e: unknown) => {
        console.error("atlas: could not load the parse problems", e);
        if (live) setFailed(true);
      });
    return () => {
      live = false;
    };
  }, [count, generation]);

  useEffect(() => closeRef.current?.focus(), []);

  const rows = list?.rows ?? [];
  const win = visibleWindow(rows.length, scrollTop, VIEWPORT, ROW_HEIGHT);
  const total = list?.meta.total ?? 0;

  return (
    <section
      className="status-problems"
      data-panel
      aria-label={t.problemsTitle}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <header className="status-problems-head">
        <h2>{t.problemsTitle}</h2>
        <button ref={closeRef} type="button" className="status-button" onClick={onClose}>
          {t.problemsClose}
        </button>
      </header>
      {failed && <p className="status-note">{t.problemsFailed}</p>}
      {list == null && !failed && <p className="status-note">{t.problemsLoading}</p>}
      {!failed && answer?.count === count && answer.generation === generation && rows.length > 0 && (
        <ExportButton note={rows.length < total ? exporting.limited : null} table={() => ({
          name: "parse-problems",
          columns: ["path", "reason"],
          // A parse-problems node list carries the full relative path in name.
          rows: rows.map((r) => [r.name, t.problemReason]),
        })} />
      )}
      {list != null && (
        <div
          className="status-problems-list"
          style={{ height: VIEWPORT }}
          tabIndex={0}
          role="list"
          aria-label={t.problemsTitle}
          onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
          data-testid="problems-list"
        >
          <div style={{ height: win.height, position: "relative" }}>
            {rows.slice(win.first, win.end).map((row, i) => (
              <button
                key={row.id}
                type="button"
                role="listitem"
                className="status-problem-row"
                style={{ top: win.offset + i * ROW_HEIGHT, height: ROW_HEIGHT }}
                aria-label={t.problemRowLabel(row.name)}
                onClick={() =>
                  void goToNode(row.id).catch((e: unknown) =>
                    console.error("atlas: could not go to the file", e),
                  )
                }
              >
                <span className="status-problem-path">{row.name}</span>
                <span className="status-problem-reason">{t.problemReason}</span>
              </button>
            ))}
          </div>
        </div>
      )}
      {list != null && rows.length < total && (
        <p className="status-note">{t.problemsMore(formatCount(rows.length), formatCount(total))}</p>
      )}
    </section>
  );
}
