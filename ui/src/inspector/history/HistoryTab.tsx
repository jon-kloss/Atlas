// The History tab (#503, SDD 17.1): what git history says about the selected
// file, or in total about a module, a district or a region: commits, first
// commit, last change, authors and the files that usually change together
// with it. No commit messages in M2.
//
// Author names are personal data: they are inserted as text on this screen
// and go nowhere else (no log, no fixture with a real name, no e-mail).

import { useEffect, useState } from "react";
import { api, type HistoryInfo, type NodeRef } from "../../api/client.ts";
import { useHistory, useRepo } from "../../state/selectors.ts";
import { historyStrings as t } from "../../strings/history.ts";
import { formatCount } from "../overview.ts";
import { barWidth, formatDate, formatShare, soleAuthor } from "./format.ts";
import "./history.css";

interface State {
  id: string;
  info: HistoryInfo;
}

function useHistoryInfo(selection: NodeRef, wanted: boolean, generation: number, phase: string) {
  const id = selection.id;
  const key = `${id}/${generation}/${phase}`;
  const [state, setState] = useState<State | null>(null);
  const [failed, setFailed] = useState(false);
  const [answered, setAnswered] = useState<string | null>(null);
  useEffect(() => {
    if (!wanted) return;
    let live = true;
    api
      .getHistory(id)
      .then((info) => {
        if (!live) return;
        setState({ id, info });
        setFailed(false);
        setAnswered(key);
      })
      .catch((e: unknown) => {
        if (!live) return;
        console.error("atlas: could not load the history", e);
        setState(null);
        setFailed(true);
        setAnswered(key);
      });
    return () => {
      live = false;
    };
  }, [key, id, wanted]);
  return { state, failed, pending: wanted && answered !== key };
}

function Facts({ info }: { info: HistoryInfo }) {
  const container = info.scope === "container";
  return (
    <dl className="history-facts" data-testid="history-facts">
      <div>
        <dt>{container ? t.facts.changes : t.facts.commits}</dt>
        <dd>{formatCount(info.commits)}</dd>
      </div>
      {container && (
        <div>
          <dt>{t.facts.files}</dt>
          <dd>{formatCount(info.files)}</dd>
        </div>
      )}
      {info.firstCommit != null && (
        <div>
          <dt>{t.facts.first}</dt>
          <dd>{formatDate(info.firstCommit)}</dd>
        </div>
      )}
      {info.lastChange != null && (
        <div>
          <dt>{t.facts.last}</dt>
          <dd>
            {formatDate(info.lastChange)}
          </dd>
        </div>
      )}
      <div>
        <dt>{t.facts.authors}</dt>
        <dd>{formatCount(info.authorsTotal)}</dd>
      </div>
    </dl>
  );
}

function Authors({ info }: { info: HistoryInfo }) {
  const basis = info.basis;
  const more = info.authorsTotal - info.authors.length;
  return (
    <section aria-labelledby="history-authors-heading">
      <h3 id="history-authors-heading">{t.authorsHeading}</h3>
      <p className="quiet history-hint">{basis === "lines" ? t.authorsByLines : t.authorsByCommits}</p>
      <ul className="history-authors" data-testid="history-authors">
        {info.authors.map((a, i) => {
          const share = formatShare(a.share);
          const count = basis === "lines" ? t.linesOf(formatCount(a.lines), a.lines) : t.commitsOf(formatCount(a.commits), a.commits);
          return (
            <li key={`${i}/${a.name}`} aria-label={t.authorRow(a.name, share, formatCount(basis === "lines" ? a.lines : a.commits), basis)}>
              <span className="history-author-name" data-testid="history-author">
                {a.name}
              </span>
              <span className="history-bar" aria-hidden="true">
                <span style={{ width: `${barWidth(a.share)}%` }} />
              </span>
              <span className="history-share">{share}</span>
              <span className="history-count quiet">{count}</span>
            </li>
          );
        })}
      </ul>
      {more > 0 && <p className="quiet history-hint">{t.authorsMore(formatCount(more))}</p>}
    </section>
  );
}

function Files({
  heading,
  hint,
  rows,
  more,
  onPick,
  empty,
  testId,
}: {
  heading: string;
  hint: string;
  rows: HistoryInfo["together"];
  more: number;
  onPick: (id: string) => void;
  empty: string | null;
  testId: string;
}) {
  const labelId = `history-${testId}-heading`;
  return (
    <section aria-labelledby={labelId}>
      <h3 id={labelId}>{heading}</h3>
      <p className="quiet history-hint">{hint}</p>
      {rows.length === 0 && empty != null && <p className="quiet">{empty}</p>}
      {rows.length > 0 && (
        <ul className="history-files" data-testid={testId}>
          {rows.map((f) => (
            <li key={f.id}>
              <button
                type="button"
                className="history-file"
                data-testid={`${testId}-row`}
                aria-label={t.togetherRow(f.path || f.name, formatShare(f.share), t.commitsOf(formatCount(f.commits), f.commits))}
                title={t.open}
                onClick={() => onPick(f.id)}
              >
                <span className="history-file-path">{f.path || f.name}</span>
                <span className="history-share">{formatShare(f.share)}</span>
                <span className="history-count quiet">{formatCount(f.commits)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {more > 0 && <p className="quiet history-hint">{t.togetherMore(formatCount(more))}</p>}
    </section>
  );
}

export function HistoryTab({ selection }: { selection: NodeRef }) {
  const history = useHistory();
  const repo = useRepo();
  const answers = ["file", "symbol", "module", "unit", "region"].includes(selection.kind);
  const wanted = answers && (history.phase === "blaming" || history.phase === "ready");
  const { state, failed, pending } = useHistoryInfo(selection, wanted, history.generation, history.phase);
  const [pickFailed, setPickFailed] = useState(false);
  useEffect(() => setPickFailed(false), [selection.id]);
  const pick = (id: string) => {
    setPickFailed(false);
    api.select(id).catch((e: unknown) => {
      console.error("atlas: could not select a file from the history", e);
      setPickFailed(true);
    });
  };
  const stale = state != null && state.id !== selection.id;

  let body: React.ReactNode;
  if (!answers) {
    body = <p className="quiet" data-testid="history-state">{t.notForKind}</p>;
  } else if (!wanted) {
    // A folder that is not a git repository has nothing to read, whatever phase says.
    const text =
      repo?.git === "none"
        ? t.noGit
        : { off: t.off, reading: t.reading, noGit: t.noGit, failed: t.readFailed }[history.phase as "off" | "reading" | "noGit" | "failed"];
    body = (
      <p className="quiet" data-testid="history-state" role="status">
        {text}
      </p>
    );
  } else if (failed && !pending) {
    body = <p className="quiet">{t.failed}</p>;
  } else if (state == null) {
    body = <p className="quiet">{t.loading}</p>;
  } else {
    const info = state.info;
    const since = info.firstCommit != null ? formatDate(info.firstCommit) : "";
    const top = info.authors[0];
    body = (
      <>
        {history.phase === "blaming" && info.basis === "commits" && <p className="quiet" data-testid="history-blaming">{t.blaming}</p>}
        {!history.complete && history.oldestTime != null && (
          <p className="quiet" data-testid="history-shallow">
            {t.shallow(formatDate(history.oldestTime))}
          </p>
        )}
        {info.ofFile != null && <p className="quiet">{t.ofFile}</p>}
        {info.commits === 0 ? (
          <p className="quiet" data-testid="history-none">{t.none}</p>
        ) : (
          <>
            <p data-testid="history-summary">
              {info.scope === "container"
                ? t.summaryContainer(formatCount(info.commits), info.commits, formatCount(info.files), info.files, since)
                : t.summaryFile(formatCount(info.commits), info.commits, since)}
              {top != null && !soleAuthor(info) && info.authorsTotal > 1 && <> {t.topAuthor(top.name, formatShare(top.share), info.basis)}</>}
              {soleAuthor(info) && <> {t.bus}</>}
            </p>
            <Facts info={info} />
            {info.authors.length > 0 && <Authors info={info} />}
            {info.scope === "file" && (
              <Files
                heading={t.togetherHeading}
                hint={t.togetherHint}
                rows={info.together}
                more={info.togetherTotal - info.together.length}
                onPick={pick}
                empty={t.togetherNone}
                testId="history-together"
              />
            )}
            {info.scope === "container" && info.busiest.length > 0 && (
              <Files
                heading={t.busiestHeading}
                hint={t.busiestHint}
                rows={info.busiest}
                more={0}
                onPick={pick}
                empty={null}
                testId="history-busiest"
              />
            )}
          </>
        )}
        {pickFailed && <p className="quiet" role="status">{t.selectFailed}</p>}
      </>
    );
  }
  return (
    <section className="history" aria-label={t.regionLabel} aria-busy={pending} data-stale={stale ? "true" : undefined}>
      {body}
    </section>
  );
}
