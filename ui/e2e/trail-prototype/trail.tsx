// Throwaway comparison for #623. Switch ?variant=blocks|flow with the same trail.
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { createScene, type MapView } from "../../src/workspace/scene";
import { ribbons } from "../../src/workspace/scenePlan";
import { Branches } from "./branches";
import {
  display, fixture, name, neighbours, origins, pageSize, peer, preview,
  type Direction, type Grain, type Selection, type Site,
} from "./fixture";
import "../../src/styles/fonts.css";
import "../../src/styles/tokens.css";
import "../../src/styles/base.css";
import "../../src/workspace/workspace.css";
import "./trail.css";

type Step = {
  node: Selection;
  via?: { site: Site; direction: Direction };
  camera?: MapView;
  flat: boolean;
  grain: Grain;
};
const firstPage = { incoming: 0, outgoing: 0, full: false };

function Source({ site, close }: { site: Site; close: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => { dialog.current!.showModal(); }, []);
  const start = site.column - 1;
  const token = site.code.slice(start).match(/^\w+/)?.[0] ?? "";
  return <dialog ref={dialog} onClose={close} aria-label="Source excerpt">
    <h2>{site.from.file.path} · {site.line}:{site.column}</h2>
    <small>{site.kind} · {site.confidence} · synthetic source</small>
    <pre>{site.line}   {site.code.slice(0, start)}<mark>{token}</mark>{site.code.slice(start + token.length)}</pre>
    <button onClick={() => dialog.current!.close()}>Close source</button>
  </dialog>;
}

function Trail({ large, resize }: { large: boolean; resize: () => void }) {
  const graph = useMemo(() => fixture(large), [large]);
  const host = useRef<HTMLDivElement>(null);
  const scene = useRef<ReturnType<typeof createScene> | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const [failed, setFailed] = useState(false);
  const [flow, setFlow] = useState(() => new URLSearchParams(location.search).get("variant") === "flow");
  const [possible, setPossible] = useState(false);
  const [hubs, setHubs] = useState(false);
  const [source, inspect] = useState<Site>();
  const [filter, setFilter] = useState("");
  const choices = useMemo(() => origins(graph, filter), [graph, filter]);
  const [steps, setSteps] = useState<Step[]>([{ node: graph.initial, flat: false, grain: "Method" }]);
  const [at, setAt] = useState(0);
  const { node, flat, grain, via } = steps[at];
  const links = useMemo(() => neighbours(graph, node, possible, hubs), [graph, node, possible, hubs]);
  const [page, setPage] = useState(firstPage);
  useLayoutEffect(() => { setPage(firstPage); }, [links, grain, at]);
  const dense = "file" in node && Math.max(links.incoming.length, links.outgoing.length) > pageSize;
  const paint = useMemo(() => display(node, !dense || page.full ? links : {
    incoming: preview(links.incoming, "incoming", grain, page.incoming),
    outgoing: preview(links.outgoing, "outgoing", grain, page.outgoing),
    hidden: links.hidden,
  }, flat), [node, links, flat, dense, page, grain]);
  const trail = steps.slice(0, at + 1).map(step => step.node);

  function focus() {
    requestAnimationFrame(() => heading.current?.focus());
  }
  function start(selection: Selection) {
    setFilter("");
    const file = "file" in selection;
    setSteps([{ node: selection, flat, grain: file ? selection.symbol ? "Method" : "File"
      : "service" in selection ? "Service" : "Module" }]);
    setAt(0);
    scene.current?.center(file ? graph.city.byId.get(selection.file.id) : undefined);
    focus();
  }
  function navigate(delta: -1 | 1) {
    if (!source && steps[at + delta]) jump(at + delta);
  }
  const actions = useRef({ start, navigate });
  useLayoutEffect(() => { actions.current = { start, navigate }; });
  useLayoutEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (source || e.ctrlKey || e.metaKey || e.shiftKey ||
        (e.target instanceof Element && e.target.closest("input, select, dialog"))) return;
      if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        navigate(e.key === "ArrowLeft" ? -1 : 1);
      } else if (!e.altKey && e.key === "2" && !flow) {
        setSteps(update({ flat: !flat }));
      } else return;
      e.preventDefault();
      e.stopPropagation();
    }
    window.addEventListener("keydown", shortcut, true);
    return () => window.removeEventListener("keydown", shortcut, true);
  });
  useLayoutEffect(() => {
    try {
      scene.current = createScene(host.current!, graph.city,
        id => actions.current.start({ file: graph.files[Number(id)] }), () => {}, () => setFailed(true),
        undefined, undefined, delta => actions.current.navigate(delta));
    } catch {
      setFailed(true);
    }
    return () => scene.current?.dispose();
  }, [graph]);
  useLayoutEffect(() => { scene.current?.paint(paint); }, [paint]);

  function update(change: Partial<Step>) {
    return steps.map((step, i) => i === at ? { ...step, ...change } : step);
  }
  function snapshot() {
    return update({ camera: scene.current?.saveView() });
  }
  function jump(index: number) {
    setSteps(snapshot());
    setAt(index);
    const saved = steps[index].camera;
    if (index !== at && saved) scene.current?.restore(saved);
    focus();
  }
  function follow(site: Site, direction: Direction, repeat: number) {
    if (repeat >= 0) return jump(repeat);
    const next = peer(site, direction);
    setSteps([...snapshot().slice(0, at + 1), { node: next, via: { site, direction }, flat, grain }]);
    setAt(at + 1);
    scene.current?.center(graph.city.byId.get(next.file.id));
    focus();
  }
  function switchView() {
    const url = new URL(location.href);
    url.searchParams.set("variant", flow ? "blocks" : "flow");
    history.replaceState(null, "", url);
    setFlow(!flow);
  }
  const branch = (direction: Direction) => <Branches
    key={[direction, at, name(node), possible, hubs, grain].join("/")}
    paging={{ offset: page[direction], move: offset => setPage({ ...page, [direction]: offset }) }}
    {...{ direction, grain, trail, follow, inspect }} sites={links[direction]} />;
  const count = ribbons(graph.city, paint).length;
  return <div className="bw investigation">
    <header>
      <strong>Atlas</strong> Trail study
      <button onClick={resize}>{large ? "65,536 files" : "8 files"} ⇄</button>
      {large && <input type="search" aria-label="Filter origins" placeholder="Filter origins" value={filter}
        onChange={e => setFilter(e.target.value)}
        onKeyDown={e => { if (e.key === "Enter" && choices.length === 1) start(choices[0]); }} />}
      <label>Start at <select value="" onChange={e => start(choices[Number(e.target.value)])}>
        <option value="" disabled>{!choices.length ? "No matches" : choices.length === 48 ? "First 48 matches" : "Choose a new origin"}</option>
        {choices.map((n, i) => <option key={i} value={i}>
          {"service" in n ? "Service" : "module" in n ? "Module" : n.symbol ? "Symbol" : "File"} · {name(n)}
        </option>)}
      </select></label>
      <label>Group by <select value={grain} onChange={e => setSteps(update({ grain: e.target.value as Grain }))}>
        {["Service", "Module", "File", "Method"].map(label => <option key={label}>{label}</option>)}
      </select></label>
      <label><input type="checkbox" checked={possible} onChange={() => setPossible(!possible)} /> Possible</label>
      {graph.hub && (hubs || links.hidden > 0) && <button aria-pressed={hubs} onClick={() => setHubs(!hubs)}>
        {hubs ? "Hide hub" : "Show hub · " + links.hidden}</button>}
    </header>
    <nav aria-label="History">
      <button disabled={!at} onClick={() => jump(at - 1)}>Back</button>
      <button disabled={at === steps.length - 1} onClick={() => jump(at + 1)}>Forward</button>
      <button disabled={steps.length === 1} onClick={() => start(node)}>Collapse to here</button>
      {steps.slice(0, at + 1).map((step, i) =>
        <button key={i} aria-current={i === at ? "step" : undefined} onClick={() => jump(i)} title={name(step.node)}>
          {step.via && (step.via.direction === "incoming" ? "← " : "→ ")}
          {i + 1} · {name(step.node, grain)}
          {step.via && " (" + step.via.site.kind + " · " + step.via.site.confidence + ")"}
        </button>)}
    </nav>
    <main className={flow ? "flow" : "compact"}>
      <div className="bw-stage" hidden={flow}>
        <div ref={host} className="bw-canvas" />
        <div className="camera">
          <button onClick={() => scene.current?.center()}>Fit map</button>
          <button onClick={() => scene.current?.zoom(1.4)}>Zoom in</button>
          <button onClick={() => scene.current?.zoom(1 / 1.4)}>Zoom out</button>
          <button onClick={() => setSteps(update({ flat: !flat }))}>{flat ? "3D" : "2D"}</button>
          {dense && <button aria-pressed={page.full} onClick={() => setPage({ ...page, full: !page.full })}>
            {page.full ? "Preview page" : "Show all (cap 150)"}
          </button>}
          {dense && !page.full && <small>Page · up to 5 per side</small>}
          <small className="ribbon-count">{failed ? "Map unavailable" : count + " ribbons"}</small>
        </div>
      </div>
      <div className="explore">
        <div className="current" data-incoming={links.incoming.length} data-outgoing={links.outgoing.length}>
          <small>Step {at + 1} · {grain} view</small>
          <h1 ref={heading} tabIndex={-1}>{name(node)}</h1>
          {via && <button onClick={() => inspect(via.site)}>Last site · {via.site.from.file.path}:{via.site.line}:{via.site.column}</button>}
          {via?.site.confidence === "possible" && !possible && <small>Historical Possible hop · filtered from results</small>}
          {"file" in node && node.file === graph.missing &&
            <small>Missing symbol · file-level evidence only. External SDK internals unavailable.</small>}
          {trail.length === 40 && <small>40 steps · collapse or return to continue.</small>}
        </div>
        {branch("incoming")}
        {branch("outgoing")}
      </div>
    </main>
    <footer>
      <span>Static dependencies · arrows show evidence direction, never execution order</span>
      <button className="switch" onClick={switchView}
        onKeyDown={e => { if (e.key === "ArrowLeft" || e.key === "ArrowRight") switchView(); }}>
        ← {flow ? "B · Focused flow" : "A · Beside blocks"} →
      </button>
      <span>{flow ? "Read left to right · follow either way" : "Pick a block to restart · drag to pan"}</span>
    </footer>
    {source && <Source site={source} close={() => inspect(undefined)} />}
  </div>;
}

function Prototype() {
  const [large, setLarge] = useState(false);
  return <Trail key={String(large)} large={large} resize={() => setLarge(!large)} />;
}
createRoot(document.getElementById("root")!).render(<Prototype />);
