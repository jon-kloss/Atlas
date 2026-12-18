// Path between (#510, SDD 6.5): the shortest dependency paths between two
// nodes. Two slots, filled from the current selection (a slot takes any
// NodeRef, so the search box can fill one later), swapped or cleared. Up to
// MAX_PATHS paths, each a chain of files; the chosen one is lit on the map
// (the highlight set) and the camera flies to its start. "No path" says both
// directions were tried and offers to ask the other way round.
//
// Rust's path query never follows Possible connections and gives no
// confidence per step, so the tool says so rather than offer a checkbox.

import { useEffect, useRef, useState } from "react";
import { api, type NodeRef } from "../api/client";
import { ApiFailure } from "../api/backend";
import type { LinksFrame } from "../api/frame";
import { litWriter } from "../state/litSet";
import { useLinks, useSelection } from "../state/selectors";
import { pathTool as text } from "../strings/path";
import { MAX_PATHS, chains, pathLight, pathSummary, pathTable, stepConfidence, weakestLink } from "./path";
import { ExportButton } from "../components/ExportButton";
import * as strings from "../strings";

type Answer =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ok"; frame: LinksFrame; from: NodeRef; to: NodeRef }
  | { status: "error"; message: string };

const canPick = (n: NodeRef | null | undefined): n is NodeRef =>
  !!n && (n.kind === "file" || n.kind === "symbol");

function fly(node: string) {
  void api
    .flyTo({ node })
    .catch((e: unknown) => console.warn("atlas: could not fly to the file", e));
}

export function PathBetween() {
  const selection = useSelection();
  const links = useLinks();
  const [from, setFrom] = useState<NodeRef | null>(null);
  const [to, setTo] = useState<NodeRef | null>(null);
  const [answer, setAnswer] = useState<Answer>({ status: "idle" });
  const [chosen, setChosen] = useState(0);
  const [possible, setPossible] = useState(false);
  const asked = useRef(0);
  const [lit] = useState(litWriter);
  const release = () => lit.release();
  useEffect(
    () => () => {
      asked.current += 1;
      release();
    },
    [],
  );

  const fromId = from?.id ?? null;
  const toId = to?.id ?? null;
  useEffect(() => {
    const n = ++asked.current;
    setChosen(0);
    // Before the connections are found "no path" would be a false answer.
    if (
      !from ||
      !to ||
      from.id === to.id ||
      links.phase === "off" ||
      links.phase === "resolving"
    ) {
      setAnswer({ status: "idle" });
      release();
      return;
    }
    setAnswer({ status: "loading" });
    api.getPathsBetween(from.id, to.id, MAX_PATHS, possible).then(
      (frame) => {
        if (n === asked.current) setAnswer({ status: "ok", frame, from, to });
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        setAnswer({
          status: "error",
          message:
            e instanceof ApiFailure && e.error.code === "noRepository"
              ? text.noRepository
              : text.failed,
        });
      },
    );
  }, [
    fromId,
    toId,
    links.generation,
    possible,
    links.phase === "off" || links.phase === "resolving",
  ]);

  const found = answer.status === "ok" ? chains(answer.frame.rows) : [];
  const chain = found[Math.min(chosen, found.length - 1)];

  // Light the chosen path and fly to its start, once per path chosen: a
  // refresh that finds the same path neither flies back nor flickers.
  const lightKey =
    answer.status === "ok" && chain && chain.steps.length > 0
      ? `${answer.from.id}|${answer.to.id}|${pathSummary(answer.frame)?.direction}|${chain.steps.map((s) => s.id).join(",")}`
      : "";
  const chosenNo = Math.min(chosen, Math.max(0, found.length - 1)) + 1;
  useEffect(() => {
    if (!lightKey || answer.status !== "ok" || !chain) {
      if (answer.status !== "loading") release();
      return;
    }
    const light = pathLight(chain);
    // Name the path the way it runs: the answer may be the other direction.
    const sum = pathSummary(answer.frame);
    const [from, to] = sum ? [sum.from.name, sum.to.name] : [answer.from.name, answer.to.name];
    const [a, b] = sum?.direction === "toFrom" ? [to, from] : [from, to];
    void lit
      .light(text.label(a, b, chosenNo), light.nodes, light.tiers)
      .catch((e: unknown) => {
        console.warn("atlas: could not light the path", e);
      });
    fly(light.nodes[0]!);
  }, [lightKey, answer.status === "loading"]);

  const swap = () => {
    setFrom(to);
    setTo(from);
  };

  return (
    <section className="tool-path" aria-labelledby="tool-path-title">
      <h3 id="tool-path-title" className="tool-title">
        {text.title}
      </h3>
      <p className="quiet">{text.hint}</p>
      <p className="quiet tool-note">{text.howTo}</p>
      <div role="group" aria-label={text.slots} className="path-slots">
        <PathSlot
          label={text.from}
          node={from}
          selection={selection}
          onSet={setFrom}
        />
        <PathSlot
          label={text.to}
          node={to}
          selection={selection}
          onSet={setTo}
        />
        <div className="path-slot-actions">
          <button
            type="button"
            className="path-button"
            onClick={swap}
            disabled={!from && !to}
          >
            {text.swap}
          </button>
        </div>
      </div>
      <label className="possible-toggle">
        <input type="checkbox" checked={possible} onChange={(e) => setPossible(e.currentTarget.checked)} />
        <span>{text.possibleBox}</span>
      </label>
      <p className="quiet tool-note">{text.possibleHint}</p>
      {links.phase === "off" || links.phase === "resolving" ? (
        <p className="quiet tool-note" data-testid="path-links">
          {text.linksOff}
        </p>
      ) : links.phase === "updating" ? (
        <p className="quiet tool-note" data-testid="path-links">
          {text.linksUpdating}
        </p>
      ) : null}
      <PathAnswer
        answer={answer}
        from={from}
        to={to}
        found={found}
        chosen={Math.min(chosen, Math.max(0, found.length - 1))}
        onChoose={setChosen}
      />
    </section>
  );
}

/** One end of the path. Takes any node: the selection today, search later. */
export function PathSlot({
  label,
  node,
  selection,
  onSet,
}: {
  label: string;
  node: NodeRef | null;
  selection: NodeRef | null | undefined;
  onSet: (n: NodeRef | null) => void;
}) {
  const usable = canPick(selection);
  return (
    <div className="path-slot" role="group" aria-label={label}>
      <span className="path-slot-label">{label}</span>
      <span
        className={`path-slot-node${node ? "" : " quiet"}`}
        data-testid={`path-slot-${label.toLowerCase()}`}
      >
        {node ? node.path || node.name : text.empty}
      </span>
      <span className="path-slot-buttons">
        <button
          type="button"
          className="path-button"
          disabled={!usable}
          title={usable ? undefined : text.selectionKind}
          aria-label={text.useSelectionFor(label)}
          onClick={() => usable && onSet(selection)}
        >
          {text.useSelection}
        </button>
        {node && (
          <button
            type="button"
            className="path-button"
            aria-label={text.clearSlot(label)}
            onClick={() => onSet(null)}
          >
            {text.clear}
          </button>
        )}
      </span>
    </div>
  );
}

function PathAnswer({
  answer,
  from,
  to,
  found,
  chosen,
  onChoose,
}: {
  answer: Answer;
  from: NodeRef | null;
  to: NodeRef | null;
  found: ReturnType<typeof chains>;
  chosen: number;
  onChoose: (i: number) => void;
}) {
  if (!from || !to) return <p className="tool-empty">{text.needTwo}</p>;
  if (from.id === to.id) return <p className="tool-empty">{text.sameNode}</p>;
  if (answer.status === "error") return <p role="alert">{answer.message}</p>;
  if (answer.status !== "ok") {
    return (
      <p className="quiet" aria-live="polite">
        {text.loading}
      </p>
    );
  }
  const summary = pathSummary(answer.frame);
  if (!summary) return <p role="alert">{text.failed}</p>;
  const a = summary.from.name;
  const b = summary.to.name;
  if (summary.direction === "none" || found.length === 0) {
    return (
      <div data-testid="path-answer">
        <p aria-live="polite" data-testid="path-summary">
          {text.none(a, b)}
        </p>
        <p className="quiet tool-note">{text.noneHint}</p>
      </div>
    );
  }
  const chain = found[chosen]!;
  return (
    <div data-testid="path-answer">
      <p aria-live="polite" aria-atomic="true" data-testid="path-summary">
        {summary.direction === "fromTo" ? text.fromTo(a, b) : text.toFrom(a, b)}{" "}
        {text.count(found.length)}.
      </p>
      <h4 className="tool-subtitle">{text.paths}</h4>
      <div role="radiogroup" aria-label={text.paths} className="path-list">
        {found.map((c, i) => (
          <label
            key={i}
            className={`path-option${i === chosen ? " is-active" : ""}`}
          >
            <input
              type="radio"
              name="path-choice"
              checked={i === chosen}
              aria-label={text.pathName(i + 1, c.steps.length)}
              onChange={() => onChoose(i)}
            />
            <span aria-hidden="true">
              {c.steps.map((s) => s.name).join(" → ")}
            </span>
          </label>
        ))}
      </div>
      {found.length >= MAX_PATHS && (
        <p className="quiet tool-note">{text.cap(MAX_PATHS)}</p>
      )}
      <p className="quiet tool-note">{text.onMap}</p>
      {weakestLink(chain) && (
        <p className="quiet tool-note" data-testid="path-weakest">
          {text.weakest(strings.connectionsStrings.confidence[weakestLink(chain)!].toLowerCase())}
        </p>
      )}
      <ExportButton
        key={chosen}
        table={() => pathTable(chain.steps)}
        note={answer.frame.meta.total > answer.frame.rows.length ? strings.exporting.limited : null}
      />
      <ol className="file-list" aria-label={text.steps(chosen + 1)}>
        {chain.steps.map((s, i) => (
          <li key={`${s.id}-${i}`}>
            <button
              type="button"
              className="row-button file-row"
              aria-label={text.stepLabel(s.path || s.name, stepConfidence(chain, i) && strings.connectionsStrings.confidence[stepConfidence(chain, i)!])}
              onClick={() => fly(s.id)}
            >
              <span className="file-name">{s.name}</span>
              <span className="file-path quiet">{s.path}</span>
              {stepConfidence(chain, i) && (
                <span className="file-path quiet" data-testid="path-step-confidence">
                  {text.stepVia(strings.connectionsStrings.confidence[stepConfidence(chain, i)!].toLowerCase())}
                </span>
              )}
            </button>
          </li>
        ))}
      </ol>
    </div>
  );
}
