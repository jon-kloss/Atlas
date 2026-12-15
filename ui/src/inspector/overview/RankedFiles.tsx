// The files below a module, district or region, ranked by the active lens
// (#139). The list is a binary node list from Rust, fetched again when the
// lens changes or a change on disk lands. A module can hold every file of a
// big repository, so only the rows in view are in the page. A row selects its
// file and flies there.

import { useEffect, useRef, useState } from "react";
import { api, type NodeListFrame } from "../../api/client.ts";
import { goToNode } from "../../regions/status/goto.ts";
import { visibleWindow } from "../../regions/status/status.ts";
import { useChangedFiles, useLens, useLinks } from "../../state/selectors.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { createLatest, formatCount, middleEllipsis, rankedRowsOf, type RankedRow } from "../overview.ts";

export const RANKED_ROW_HEIGHT = 28;
const VIEWPORT = 320;
/** At or below this many rows every row is drawn. */
const PLAIN_LIMIT = 50;

interface Props {
  /** The container to rank, or `null` for every file of the repository. */
  container: string | null;
  /** Show only the first rows (the top files of a district); no scrolling. */
  limit?: number;
  title: (n: string) => string;
}

function Row({ row, unit, style }: { row: RankedRow; unit: string; style?: React.CSSProperties }) {
  const value =
    unit === "lines"
      ? t.rankedValueLines(formatCount(row.value))
      : unit !== ""
        ? t.rankedValue(formatCount(row.value), unit)
        : null;
  return (
    <div role="listitem" style={style}>
      <button
        type="button"
        className="symbol-row"
        aria-label={t.rankedRowLabel(row.path, value)}
        title={row.path}
        data-testid="ranked-row"
        onClick={() =>
          void goToNode(row.id).catch((e: unknown) => console.error("atlas: could not go to the file", e))
        }
      >
        <span className="symbol-name">{middleEllipsis(row.path, 44)}</span>
        {value != null && <span className="symbol-line">{value}</span>}
      </button>
    </div>
  );
}

export function RankedFiles({ container, limit, title }: Props) {
  const lens = useLens();
  const changed = useChangedFiles();
  const links = useLinks();
  const [state, setState] = useState<{ key: string; frame: NodeListFrame } | null>(null);
  const [failed, setFailed] = useState(false);
  const [scrollTop, setScrollTop] = useState(0);
  const latest = useRef(createLatest());
  const key = `${container ?? ""}/${lens}`;
  // A new container or lens starts at the top, as the list element does.
  useEffect(() => setScrollTop(0), [key]);

  useEffect(() => {
    const ticket = latest.current.begin();
    api
      .listRankedFiles(container, lens)
      .then((frame) => {
        if (!latest.current.current(ticket)) return;
        setState({ key, frame });
        setFailed(false);
      })
      .catch((e: unknown) => {
        if (!latest.current.current(ticket)) return;
        console.error("atlas: could not load the ranked files", e);
        setFailed(true);
      });
    return () => {
      // A newer request (or unmount) makes this answer stale.
      latest.current.begin();
    };
  }, [container, lens, key, changed.generation]);

  // Rows for another container or lens are never shown as if they were these.
  const shown = state?.key === key ? state.frame : null;
  const all = shown ? rankedRowsOf(shown) : [];
  const rows = limit != null ? all.slice(0, limit) : all;
  const unit = shown?.meta.valueUnit ?? "";
  const total = shown?.meta.total ?? 0;

  return (
    <section className="overview-ranked" aria-label={t.rankedLabel(t.lensName[lens])} aria-busy={shown == null && !failed}>
      <h3>{title(formatCount(total))}</h3>
      {lens !== "size" && !links.measuresCurrent && (
        <p className="quiet" data-testid="ranked-not-measured">
          {t.rankedNotMeasured}
        </p>
      )}
      {failed && <p className="quiet">{t.rankedFailed}</p>}
      {shown != null && rows.length === 0 && <p className="quiet">{t.rankedNone}</p>}
      {shown == null && !failed && <p className="quiet">{t.loading}</p>}
      {rows.length > 0 && (rows.length <= PLAIN_LIMIT ? (
        <div className="symbol-list" role="list" data-testid="ranked-list">
          {rows.map((r) => (
            <Row key={r.id} row={r} unit={unit} />
          ))}
        </div>
      ) : (
        <Windowed key={key} rows={rows} unit={unit} scrollTop={scrollTop} onScroll={setScrollTop} />
      ))}
      {rows.length > 0 && total > rows.length && (
        <p className="quiet">{t.rankedPartial(formatCount(rows.length), formatCount(total))}</p>
      )}
    </section>
  );
}

function Windowed({
  rows,
  unit,
  scrollTop,
  onScroll,
}: {
  rows: readonly RankedRow[];
  unit: string;
  scrollTop: number;
  onScroll: (top: number) => void;
}) {
  const win = visibleWindow(rows.length, scrollTop, VIEWPORT, RANKED_ROW_HEIGHT);
  return (
    <div
      className="symbol-list is-windowed"
      role="list"
      style={{ height: VIEWPORT }}
      tabIndex={0}
      onScroll={(e) => onScroll(e.currentTarget.scrollTop)}
      data-testid="ranked-list"
    >
      <div style={{ height: win.height, position: "relative" }}>
        {rows.slice(win.first, win.end).map((r, k) => (
          <Row
            key={r.id}
            row={r}
            unit={unit}
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              top: win.offset + k * RANKED_ROW_HEIGHT,
              height: RANKED_ROW_HEIGHT,
            }}
          />
        ))}
      </div>
    </div>
  );
}
