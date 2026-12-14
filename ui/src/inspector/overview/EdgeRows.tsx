// A section of connection rows in an Overview (#447): at most 20 rows, each
// selects the other end and flies to it. Confidence is a word and a line
// style (solid, dashed, dotted), never colour alone.

import type { Confidence } from "../../api/bindings.ts";
import type { LinkRow } from "../../api/frame.ts";
import { goToNode } from "../../regions/status/goto.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { formatCount } from "../overview.ts";
import { MAX_EDGE_ROWS, sectionRows, type EdgeSection } from "./edgeRows.ts";
import type { ConnectionsState } from "./useConnections.ts";

interface Props {
  section: EdgeSection;
  title: (n: string) => string;
  state: ConnectionsState;
  /**
   * Opens the Connections tab (#448). Absent until that tab exists: the
   * section then says how many rows it leaves out and offers no button.
   */
  onShowAll?: () => void;
}

const LINE: Record<Confidence, string> = {
  exact: "solid",
  resolved: "solid",
  likely: "dashed",
  possible: "dotted",
};

export function EdgeRows({ section, title, state, onShowAll }: Props) {
  if (state.rows == null) return null;
  const all = sectionRows(state.rows, section);
  const shown = all.slice(0, MAX_EDGE_ROWS);
  return (
    <section className="overview-edges" aria-label={title(formatCount(all.length))} data-testid={`edges-${section}`}>
      <h3>{title(formatCount(all.length))}</h3>
      {all.length === 0 ? (
        <p className="quiet">{t.edgesNone}</p>
      ) : (
        <ul className="overview-links">
          {shown.map((r, i) => (
            <EdgeRow key={`${r.id}-${r.edgeKind}-${r.direction}-${i}`} row={r} />
          ))}
        </ul>
      )}
      {all.length > shown.length && (
        <p className="quiet">
          {t.childrenPartial(formatCount(shown.length), formatCount(all.length))}
          {onShowAll && (
            <>
              {" "}
              <button type="button" className="link-button" data-testid="edges-show-all" onClick={onShowAll}>
                {t.edgesShowAll}
              </button>
            </>
          )}
        </p>
      )}
    </section>
  );
}

function EdgeRow({ row }: { row: LinkRow }) {
  const confidence = row.confidence ?? "possible";
  const name = row.path || row.name;
  const word = t.confidence[confidence];
  return (
    <li className="edge-row">
      <button
        type="button"
        className="link-button inspector-file-link"
        data-testid="edge-row"
        aria-label={t.edgeRowLabel(name, word, row.count)}
        onClick={() =>
          void goToNode(row.id).catch((e: unknown) => console.error("atlas: could not go to the node", e))
        }
      >
        {name}
      </button>
      <span className="edge-confidence" data-line={LINE[confidence]} data-confidence={confidence}>
        {word}
        {row.count > 1 ? ` · ${t.edgeReferences(row.count)}` : ""}
      </span>
    </li>
  );
}
