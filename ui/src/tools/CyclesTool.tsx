// Cycles (#509, story 27, SDD 6.5): every ring of files, or of folders, that
// depend on each other, one per strongly connected component (Q11), largest
// first. Choosing one lights its members with the highlight set and flies to
// the first member on its loop; choosing it again puts the map back. The
// loop drawn as ribbons follows story 10 (focus) and is not here.
//
// What the tool lit is cleared when the panel closes, when the scope or the
// Possible toggle changes, and when the chosen ring is gone after the
// connections change. It is cleared only while it is still the tool's own:
// a set another tool lit since (a search set kept with Shift+Enter) stays,
// and a set cleared or replaced elsewhere (the legend's Clear) un-chooses
// the ring. (#549, #518: the shared litWriter() owns the rule.)

import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/client";
import { litWriter } from "../state/litSet";
import type { LinksFrame } from "../api/frame";
import { useHighlight, useLinks } from "../state/selectors";
import { cyclesTool as text } from "../strings/cycles";
import { LinksNote, failureText, fly, notePhase, number } from "./common";
import { LIST_ROWS, cycleLight, cycleStart, cyclesOf, membersTable, ringsTable, type Cycle } from "./cycles";
import { ExportButton } from "../components/ExportButton";
import { exporting } from "../strings";

type Answer =
  | { status: "loading"; frame: LinksFrame | null }
  | { status: "ok"; frame: LinksFrame }
  | { status: "error"; message: string };


export function CyclesTool() {
  const links = useLinks();
  const [modules, setModules] = useState(false);
  const [possible, setPossible] = useState(false);
  const [answer, setAnswer] = useState<Answer>({ status: "loading", frame: null });
  const [chosen, setChosen] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const [allMembers, setAllMembers] = useState(false);
  const asked = useRef(0);
  const highlight = useHighlight();
  const now = useRef(highlight);
  now.current = highlight;
  // The label this tool lit, while it believes the set is its own, and
  // whether the map has shown it back yet.
  const lit = useRef<string | null>(null);
  const seen = useRef(false);
  const writer = useRef(litWriter());

  const release = () => {
    const mine = lit.current;
    if (mine === null) return;
    lit.current = null;
    seen.current = false;
    // Clears only a set this writer still owns (#518): a kept search set stays.
    writer.current.release();
  };

  useEffect(
    () => () => {
      asked.current += 1;
      release();
    },
    [],
  );

  // The set was cleared or replaced elsewhere: the ring is no longer chosen.
  useEffect(() => {
    const mine = lit.current;
    if (mine === null) return;
    if (highlight !== null && highlight.label === mine) {
      seen.current = true;
    } else if (seen.current) {
      lit.current = null;
      seen.current = false;
      setChosen(null);
      setAllMembers(false);
    }
  }, [highlight]);

  useEffect(() => {
    const n = ++asked.current;
    setAnswer((a) => ({ status: "loading", frame: a.status === "error" ? null : a.frame }));
    api.listCycles(modules, possible).then(
      (frame) => {
        if (n === asked.current) setAnswer({ status: "ok", frame });
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        setAnswer({ status: "error", message: failureText(e, text.noRepository, text.failed) });
        setChosen(null);
        release();
      },
    );
  }, [modules, possible, links.generation]);

  const frame = answer.status === "error" ? null : answer.frame;
  const cycles = useMemo(() => (frame ? cyclesOf(frame) : []), [frame]);
  const current = cycles.find((c) => c.key === chosen) ?? null;

  // A chosen ring that is gone (the connections changed) puts the map back.
  useEffect(() => {
    if (answer.status !== "ok" || chosen === null) return;
    if (!cycles.some((c) => c.key === chosen)) {
      setChosen(null);
      release();
    }
  }, [answer, chosen]);

  const choose = (c: Cycle) => {
    if (chosen === c.key) {
      setChosen(null);
      setAllMembers(false);
      release();
      return;
    }
    setChosen(c.key);
    setAllMembers(false);
    const light = cycleLight(c);
    // Set before the call resolves, so a release in between still clears it.
    lit.current = text.label(c.size, modules);
    seen.current = false;
    void writer.current
      .light(text.label(c.size, modules), light.nodes, light.tiers)
      .catch((e: unknown) => console.warn("atlas: could not light the cycle", e));
    const start = cycleStart(c);
    if (start) fly(start);
  };

  const switchScope = (m: boolean) => {
    setModules(m);
    // Another scope's rings must never show under this one's name.
    setAnswer({ status: "loading", frame: null });
    setChosen(null);
    setAll(false);
    release();
  };

  return (
    <section className="tool-cycles" aria-labelledby="tool-cycles-title">
      <h3 id="tool-cycles-title" className="tool-title">
        {text.name}
      </h3>
      <p className="quiet">{text.hint}</p>
      <div className="tool-controls">
        <div role="radiogroup" aria-label={text.scope} className="depth-control">
          <span className="depth-label" aria-hidden="true">
            {text.scope}
          </span>
          {[false, true].map((m) => (
            <label key={String(m)} className={`depth-option${m === modules ? " is-active" : ""}`}>
              <input type="radio" name="cycle-scope" checked={m === modules} onChange={() => switchScope(m)} aria-label={m ? text.modules : text.files} />
              <span aria-hidden="true">{m ? text.modules : text.files}</span>
            </label>
          ))}
        </div>
        <label className="possible-toggle">
          <input type="checkbox" checked={possible} onChange={(e) => {
              setPossible(e.currentTarget.checked);
              setChosen(null);
              setAllMembers(false);
              release();
            }} />
          <span>{text.possible}</span>
        </label>
        <p className="quiet tool-note">{text.possibleHint}</p>
      </div>
      <LinksNote phase={notePhase(links.phase, cycles.length > 0)} off={text.linksOff} updating={text.linksUpdating} testId="cycles-links" />
      {answer.status === "error" ? (
        <p role="alert">{answer.message}</p>
      ) : answer.status === "loading" && frame === null ? (
        <p className="quiet" aria-live="polite">
          {text.loading}
        </p>
      ) : (
        <div aria-busy={answer.status === "loading"} className="cycles-answer" data-testid="cycles-answer">
          <CycleSummary cycles={cycles} modules={modules} />
          {cycles.length > 0 && (
            <>
              <h4 className="tool-subtitle">{text.list}</h4>
              {answer.status === "ok" && (
                <ExportButton key={`${modules}/${possible}/${links.generation}`} table={() => ringsTable(cycles)}
                  note={answer.frame.meta.total > answer.frame.rows.length ? exporting.limited : null} />
              )}
              <ul className="count-list cycle-list" aria-label={text.list}>
                {(all ? cycles : cycles.slice(0, LIST_ROWS)).map((c) => (
                  <li key={c.key} className={`cycle-row${c.key === chosen ? " is-chosen" : ""}`}>
                    <button
                      type="button"
                      className="row-button cycle-button"
                      aria-pressed={c.key === chosen}
                      aria-label={text.rowLabel(c.size, modules, c.members[0]?.path || c.members[0]?.name || "")}
                      onClick={() => choose(c)}
                    >
                      <span>{text.row(c.size, modules)}</span>
                      <span className="file-path quiet">{c.members[0]?.path || c.members[0]?.name}</span>
                    </button>
                    <span className="count">{number.format(c.size)}</span>
                  </li>
                ))}
              </ul>
              {!all && cycles.length > LIST_ROWS && (
                <button type="button" className="row-button show-all" onClick={() => setAll(true)}>
                  {text.showAll(cycles.length - LIST_ROWS)}
                </button>
              )}
              {current && (
                <Members
                  ready={answer.status === "ok"}
                  cycle={current}
                  lit={highlight !== null && highlight.label === lit.current ? highlight.lit : current.members.length}
                  all={allMembers}
                  notOnMap={highlight !== null && highlight.label === lit.current ? highlight.notOnMap : 0}
                  onAll={() => setAllMembers(true)}
                />
              )}
              <p className="quiet tool-note">{text.staticAnalysis}</p>
            </>
          )}
        </div>
      )}
    </section>
  );
}

function CycleSummary({ cycles, modules }: { cycles: Cycle[]; modules: boolean }) {
  if (cycles.length === 0) return <p className="tool-empty" data-testid="cycles-summary">{text.none(modules)}</p>;
  const largest = cycles.reduce((m, c) => Math.max(m, c.size), 0);
  return (
    <p className="blast-summary" aria-live="polite" aria-atomic="true" data-testid="cycles-summary">
      {text.summary(number.format(cycles.length), cycles.length, number.format(largest), modules)}.
    </p>
  );
}

function Members({ cycle, lit, all, notOnMap, onAll, ready }: { cycle: Cycle; lit: number; all: boolean; notOnMap: number; onAll: () => void; ready: boolean }) {
  const onLoop = cycle.members.filter((m) => m.count > 0);
  const shown = all ? cycle.members : cycle.members.slice(0, LIST_ROWS);
  return (
    <div className="cycle-members" data-testid="cycle-members">
      <p className="quiet tool-note" data-testid="cycle-lit">{text.onMap(number.format(lit), lit)}{lit === 0 && notOnMap > 0 && ` ${text.noneLit(number.format(notOnMap))}`}</p>
      <h4 className="tool-subtitle">{text.members}</h4>
      {ready && <ExportButton key={cycle.key} table={() => membersTable(cycle)}
        note={cycle.members.length < cycle.size ? exporting.limited : null} />}
      <ol className="file-list" aria-label={text.members}>
        {shown.map((m, i) => (
          <li key={m.id}>
            {i === onLoop.length && onLoop.length > 0 && <span className="quiet tool-note">{text.offLoop}</span>}
            <button type="button" className="row-button file-row" aria-label={text.flyTo(m.path || m.name)} onClick={() => fly(m.id)}>
              <span className="file-name">{m.name}</span>
              <span className="file-path quiet">{m.path}</span>
            </button>
          </li>
        ))}
      </ol>
      {!all && cycle.members.length > LIST_ROWS && (
        <button type="button" className="row-button show-all" onClick={onAll}>
          {text.showAll(cycle.members.length - LIST_ROWS)}
        </button>
      )}
      {cycle.members.length < cycle.size && (
        <p className="quiet tool-note">{text.shown(number.format(cycle.members.length), number.format(cycle.size))}</p>
      )}
    </div>
  );
}
