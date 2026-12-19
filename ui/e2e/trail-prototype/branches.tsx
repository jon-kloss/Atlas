import { useState, type ReactNode } from "react";
import { group, name, pageSize, pair, peer, type Direction, type Grain, type Selection, type Site } from "./fixture";

type Paging = { offset: number; move: (offset: number) => void };

type Props = {
  direction: Direction;
  sites: Site[];
  grain: Grain;
  trail: Selection[];
  follow: (site: Site, direction: Direction, repeat: number) => void;
  inspect: (site: Site) => void;
  paging: Paging;
};

function Page<T>({ rows, render, paging }: { rows: T[]; render: (row: T) => ReactNode; paging?: Paging }) {
  const [local, setLocal] = useState(0);
  const { offset, move } = paging ?? { offset: local, move: setLocal };
  return <>
    {rows.slice(offset, offset + pageSize).map(render)}
    {rows.length > pageSize && <div className="paging">
      <button disabled={!offset} onClick={() => move(offset - pageSize)}>Previous</button>
      {offset + 1}–{Math.min(rows.length, offset + pageSize)} of {rows.length}
      <button disabled={offset + pageSize >= rows.length} onClick={() => move(offset + pageSize)}>Show more</button>
    </div>}
  </>;
}

function Evidence({ site, props }: { site: Site; props: Props }) {
  const { direction, trail } = props;
  const next = peer(site, direction);
  const repeat = trail.findIndex(node => name(node) === name(next));
  const recursive = name(site.from) === name(site.to);
  const action = repeat >= 0 ? "Return to step " + (repeat + 1)
    : direction === "incoming" ? "Follow upstream" : "Follow downstream";
  return <article data-confidence={site.confidence}>
    <small>{site.kind} · {site.confidence} · {site.kind === "Imports" ? "File-level only"
      : site.confidence === "likely" || site.confidence === "possible" ? "Inferred call" : "Static call"}</small>
    <div>{name(site.from)} → {name(site.to)}</div>
    {site.recorded && <small>Recorded on {site.recorded} · sample span</small>}
    {recursive && <small>Recursive call · same symbol</small>}
    <button onClick={() => props.inspect(site)}>Source {site.line}:{site.column}</button>
    <button disabled={trail.length >= 40 && repeat < 0}
      onClick={() => props.follow(site, direction, repeat)}>{action}</button>
  </article>;
}

export function Branches(props: Props) {
  const { direction, grain, sites } = props;
  const incoming = direction === "incoming";
  function evidence(rows: Site[]) {
    return <Page rows={rows} paging={grain === "Method" ? props.paging : undefined} render={site =>
      <Evidence key={pair(site) + "/" + site.line + "/" + site.column} site={site} props={props} />} />;
  }
  function pairs(rows: Site[]) {
    return <Page rows={group(rows, pair)} paging={grain === "File" ? props.paging : undefined} render={([key, refs]) =>
      <details key={key}>
        <summary>{key} · {refs.length} {refs.length === 1 ? "ref" : "refs"}</summary>
        {evidence(refs)}
      </details>} />;
  }
  function bundles() {
    return <Page rows={group(sites, site => name(peer(site, direction), grain))} paging={props.paging} render={([key, refs]) =>
      <details key={key}>
        <summary><b>{key}</b> · {group(refs, pair).length} pairs · {refs.length} refs
          <small>{group(refs, s => s.kind + " · " + s.confidence).map(([kind, r]) =>
            kind + " × " + r.length).join(" / ")}</small>
        </summary>
        {pairs(refs)}
      </details>} />;
  }
  return <section aria-label={direction} className={direction}>
    <h2>{incoming ? "Incoming" : "Outgoing"} <span>{sites.length} refs</span></h2>
    {!sites.length ? <small>No visible links. Hidden or unresolved links may exist.</small>
      : grain === "Method" ? evidence(sites) : grain === "File" ? pairs(sites) : bundles()}
  </section>;
}
