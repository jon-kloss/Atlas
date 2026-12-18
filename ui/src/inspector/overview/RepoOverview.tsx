// With nothing selected (#139): the facts about the whole repository that the
// index gives, headed "Shape" (SDD 11.1), under the briefing and tour (#367).

import { useEffect, useRef, useState } from "react";
import { api, type RepoOverview as RepoData } from "../../api/client.ts";
import { useChangedFiles, useIndex, useRepo } from "../../state/selectors.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { createLatest, formatCount, formatCountText, kindOfFileLabel } from "../overview.ts";
import { useRetainedOverview } from "../useRetainedOverview.ts";
import { Languages } from "./Languages.tsx";
import { TopList } from "./TopList.tsx";
import { FirstOpenPanel } from "../../tour/FirstOpenPanel.tsx";

export function RepoOverview() {
  const index = useIndex();
  const repo = useRepo();
  const changed = useChangedFiles();
  const ready = index.phase === "ready" || index.phase === "updating";
  const errored = index.phase === "error";
  const retained = useRetainedOverview(errored ? index.error ?? null : null);
  const name = repo?.name ?? null;
  const [data, setData] = useState<{ name: string; shape: RepoData } | null>(null);
  const latest = useRef(createLatest());

  // Once per repository after the index reaches Ready, and again when a
  // change on disk lands.
  useEffect(() => {
    const ticket = latest.current.begin();
    // After an index error the last good overview stays (#487).
    if (name == null || (!ready && !errored)) {
      setData(null);
      return;
    }
    if (!ready) return;
    api
      .getRepoOverview()
      .then((o) => {
        if (latest.current.current(ticket) && o.kind === "repo") setData({ name, shape: o });
      })
      .catch((e: unknown) => {
        if (latest.current.current(ticket)) console.error("atlas: could not load the repository shape", e);
      });
  }, [ready, errored, name, changed.generation]);

  const cached = data && data.name === name ? data.shape : null;
  const o = retained === undefined ? cached : retained;
  if (!o) {
    // The SDD is silent on an empty inspector, so one line says why (#487).
    if (index.phase === "noRepo") return <p className="quiet inspector-empty" data-testid="inspector-empty">{t.emptyNoRepo}</p>;
    if (errored) {
      return <p className="quiet inspector-empty" data-testid="inspector-empty">{retained === null ? t.emptyError : t.overviewUnavailable}</p>;
    }
    return null;
  }
  return (
    <div className="inspector-content" data-testid="repo-overview">
      <header className="inspector-header">
        <h2 className="inspector-name" data-testid="inspector-name">
          {o.name}
        </h2>
        <p className="inspector-kind">{t.shapeTitle}</p>
      </header>
      <FirstOpenPanel />
      <div className="overview" role="region" aria-label={t.shapeLabel}>
        <dl className="overview-facts" aria-label={t.metricsLabel}>
          <dt>{t.rowFiles}</dt>
          <dd>{formatCount(o.files)}</dd>
          <dt>{t.rowLinesTotal}</dt>
          <dd>{formatCountText(o.lines)}</dd>
          <dt>{t.rowUnits}</dt>
          <dd>{formatCount(o.units)}</dd>
        </dl>
        <Languages languages={o.languages} totalLines={o.lines} />
        {o.kinds.length > 0 && (
        <section className="overview-kinds" aria-label={t.kindsLabel}>
          <h3>{t.kindsTitle}</h3>
          <dl className="overview-facts">
            {o.kinds.map((k) => (
              <div key={k.kind} className="overview-fact-row">
                <dt>{kindOfFileLabel(k.kind)}</dt>
                <dd>{formatCount(k.files)}</dd>
              </div>
            ))}
          </dl>
        </section>
        )}
        <TopList />
      </div>
    </div>
  );
}
