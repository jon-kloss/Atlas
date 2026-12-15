// Blast radius (#449, SDD 6.5, usability ideas 7.2): everything that depends
// on the selection, to a chosen depth (1 to 5, default 2), with counts per
// depth and per district, and lit on the map by depth: direct dependants
// brightest, each later layer dimmer. Rows fly to their file; they never
// select it, since the selection is what the tool answers about.
//
// The answer follows the selection, the depth, the Possible toggle and each
// change of the connections (`links.generation`). What the tool lit is
// cleared when the panel closes or nothing is selected.

import { useEffect, useRef, useState } from "react";
import { api, type NodeRef } from "../api/client";
import { ApiFailure } from "../api/backend";
import type { LinksFrame } from "../api/frame";
import { useLinks, useSelection } from "../state/selectors";
import * as text from "../strings";
import { ExportButton } from "../components/ExportButton";
import { DEFAULT_DEPTH, MAX_DEPTH, MAX_LISTED, blastLight, blastSummary, blastTable, rowsByDepth } from "./blast";

const number = new Intl.NumberFormat("en-US");

type Answer =
  | { status: "idle" }
  | { status: "loading"; frame: LinksFrame | null }
  | { status: "ok"; frame: LinksFrame; node: NodeRef }
  | { status: "error"; message: string };

function errorText(e: unknown): string {
  if (e instanceof ApiFailure && e.error.code === "noRepository") return text.tools.noRepository;
  return text.tools.failed;
}

function fly(node: string) {
  void api.flyTo({ node }).catch((e: unknown) => {
    console.warn("atlas: could not fly to the file", e);
  });
}

export function BlastRadius() {
  const selection = useSelection();
  const links = useLinks();
  const [depth, setDepth] = useState(DEFAULT_DEPTH);
  const [possible, setPossible] = useState(false);
  const [answer, setAnswer] = useState<Answer>({ status: "idle" });
  // Counts requests, so a late answer to an older one is dropped.
  const asked = useRef(0);
  // Whether what is lit on the map is this tool's.
  const lit = useRef(false);

  const release = () => {
    if (!lit.current) return;
    lit.current = false;
    void api.clearHighlight().catch((e: unknown) => console.warn("atlas: could not clear the highlight", e));
  };

  // Clear what the tool lit when the panel closes, and drop any answer
  // still on its way, so it cannot light the map after the panel is gone.
  useEffect(
    () => () => {
      asked.current += 1;
      release();
    },
    [],
  );

  const selectedId = selection?.id ?? null;
  const selectionRef = useRef(selection);
  selectionRef.current = selection;

  useEffect(() => {
    const node = selectionRef.current;
    const n = ++asked.current;
    if (!node) {
      setAnswer({ status: "idle" });
      release();
      return;
    }
    // The last answer stays on screen (marked busy) only for the same node:
    // another node's dependants must never show as this one's.
    setAnswer((a) => ({ status: "loading", frame: a.status === "ok" && a.node.id === node.id ? a.frame : null }));
    api.getBlastRadius(node.id, depth, possible).then(
      (frame) => {
        if (n !== asked.current) return;
        setAnswer({ status: "ok", frame, node });
        const light = blastLight(node, frame.rows);
        if (light.nodes.length === 0) {
          release();
          return;
        }
        lit.current = true;
        void api
          .setHighlight(text.tools.label(node.name, depth), light.nodes, light.tiers)
          .catch((e: unknown) => console.warn("atlas: could not light the blast radius", e));
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        setAnswer({ status: "error", message: errorText(e) });
        release();
      },
    );
  }, [selectedId, depth, possible, links.generation]);

  return (
    <section className="tool-blast" aria-labelledby="tool-blast-title">
      <h3 id="tool-blast-title" className="tool-title">
        {text.tools.blast}
      </h3>
      <p className="quiet">{text.tools.blastHint}</p>
      <div className="tool-controls">
        <div role="radiogroup" aria-label={text.tools.depth} className="depth-control">
          <span className="depth-label" aria-hidden="true">
            {text.tools.depth}
          </span>
          {Array.from({ length: MAX_DEPTH }, (_, i) => i + 1).map((d) => (
            <label key={d} className={`depth-option${d === depth ? " is-active" : ""}`}>
              <input
                type="radio"
                name="blast-depth"
                value={d}
                checked={d === depth}
                aria-label={text.tools.depthName(d)}
                onChange={() => setDepth(d)}
              />
              <span aria-hidden="true">{d}</span>
            </label>
          ))}
        </div>
        <label className="possible-toggle">
          <input type="checkbox" checked={possible} onChange={(e) => setPossible(e.currentTarget.checked)} />
          <span>{text.tools.possible}</span>
        </label>
        <p className="quiet tool-note">{text.tools.possibleHint}</p>
      </div>
      {links.phase === "off" || links.phase === "resolving" ? (
        <p className="quiet tool-note" data-testid="blast-links">
          {text.tools.linksOff}
        </p>
      ) : links.phase === "updating" ? (
        <p className="quiet tool-note" data-testid="blast-links">
          {text.tools.linksUpdating}
        </p>
      ) : null}
      <BlastAnswer answer={answer} listKey={`${selectedId}:${depth}:${possible}`} />
    </section>
  );
}

function BlastAnswer({ answer, listKey }: { answer: Answer; listKey: string }) {
  if (answer.status === "idle") return <p className="tool-empty">{text.tools.noSelection}</p>;
  if (answer.status === "error") return <p role="alert">{answer.message}</p>;
  if (answer.status === "loading" && answer.frame == null) {
    return (
      <p className="quiet" aria-live="polite">
        {text.tools.loading}
      </p>
    );
  }
  const frame = answer.status === "ok" ? answer.frame : answer.frame!;
  const summary = blastSummary(frame);
  if (!summary) return <p role="alert">{text.tools.failed}</p>;
  const files = frame.meta.total;
  const districts = summary.perDistrict.length;
  const groups = rowsByDepth(frame.rows);
  return (
    <div className="blast-answer" aria-busy={answer.status === "loading"} data-testid="blast-answer">
      <p className="blast-summary" aria-live="polite" aria-atomic="true">
        {files === 0
          ? text.tools.none(summary.depth)
          : `${text.tools.summary(number.format(files), files, number.format(districts), districts)}, ${text.tools.within(summary.depth)}.`}
      </p>
      <p className="quiet tool-note" data-testid="blast-grain">
        {frame.meta.grain === "symbol" ? text.tools.grainSymbol : text.tools.grainFile}{" "}
        {text.tools.staticAnalysis}{" "}
        {frame.meta.includePossible ? text.tools.withPossible : text.tools.withoutPossible}
      </p>
      {files > 0 && (
        <>
          <p className="quiet tool-note">{text.tools.onMap}</p>
          <h4 className="tool-subtitle">{text.tools.perDepth}</h4>
          <ul className="count-list" aria-label={text.tools.perDepth}>
            {summary.perDepth.map((n, i) => (
              <li key={i} className="count-row" data-tier={Math.min(i, 3)}>
                <span>{text.tools.depthRow(i + 1)}</span>
                <span className="count">{number.format(n)}</span>
              </li>
            ))}
          </ul>
          <h4 className="tool-subtitle">{text.tools.perDistrict}</h4>
          <ul className="count-list" aria-label={text.tools.perDistrict}>
            {summary.perDistrict.map((d) => (
              <li key={d.district.id} className="count-row">
                <button type="button" className="row-button" onClick={() => fly(d.district.id)}>
                  {d.district.name}
                </button>
                <span className="count">{number.format(d.count)}</span>
              </li>
            ))}
          </ul>
          <ExportButton
            key={listKey}
            table={() => blastTable(frame.rows)}
            note={files > frame.rows.length ? text.exporting.partial(number.format(frame.rows.length), number.format(files)) : null}
          />
          <h4 className="tool-subtitle">{text.tools.files}</h4>
          {groups.map((g) => (
            <ul key={g.depth} className="file-list" aria-label={text.tools.depthRow(g.depth)}>
              {g.rows.map((r) => (
                <li key={r.id}>
                  <button
                    type="button"
                    className="row-button file-row"
                    aria-label={text.tools.flyTo(r.path || r.name)}
                    onClick={() => fly(r.id)}
                  >
                    <span className="file-name">{r.name}</span>
                    <span className="file-path quiet">{r.path}</span>
                  </button>
                </li>
              ))}
            </ul>
          ))}
          {frame.rows.length > MAX_LISTED || files > frame.rows.length ? (
            <p className="quiet tool-note">
              {text.tools.shown(number.format(Math.min(MAX_LISTED, frame.rows.length)), number.format(files))}
            </p>
          ) : null}
          {files > frame.rows.length ? (
            <p className="quiet tool-note" data-testid="blast-partial">
              {text.tools.partlyLit(number.format(frame.rows.length))}
            </p>
          ) : null}
        </>
      )}
    </div>
  );
}
