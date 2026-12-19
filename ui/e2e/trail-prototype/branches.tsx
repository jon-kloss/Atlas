import { useState, type ReactNode } from "react";
import { group, name, pair, peer, type Direction, type Grain, type Selection, type Site } from "./fixture";

type Props = {
  direction: Direction;
  sites: Site[];
  grain: Grain;
  trail: Selection[];
  follow: (site: Site, direction: Direction, repeat: number) => void;
  inspect: (site: Site) => void;
};

function Page<T>({ rows, render }: { rows: T[]; render: (row: T) => ReactNode }) {
  const [offset, setOffset] = useState(0);
  const size = 5;
  return <>
    {rows.slice(offset, offset + size).map(render)}
    {rows.length > size && <div className="paging">
      <button disabled={!offset} onClick={() => setOffset(offset - size)}>Previous</button>
      {offset + 1}–{Math.min(rows.length, offset + size)} of {rows.length}
      <button disabled={offset + size >= rows.length} onClick={() => setOffset(offset + size)}>Show more</button>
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
    return <Page rows={rows} render={site =>
      <Evidence key={pair(site) + "/" + site.line + "/" + site.column} site={site} props={props} />} />;
  }
  function pairs(rows: Site[]) {
    return <Page rows={group(rows, pair)} render={([key, refs]) =>
      <details key={key}>
        <summary>{key} · {refs.length} refs</summary>
        {evidence(refs)}
      </details>} />;
  }
  function bundles() {
    return <Page rows={group(sites, site => name(peer(site, direction), grain))} render={([key, refs]) =>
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
