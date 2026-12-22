import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/client";
import {
  useSelection,
  useCodeRequest,
  useSearchOpen,
  useIndex,
  useLens,
  useMode,
  useActiveTheme,
  useOpenTool,
} from "../state/selectors";
import { closeTool, setSearchOpen, toggleTool } from "../state/store";
import { Inspector } from "../inspector/Inspector";
import { SearchBox, SearchKey, useSearchReselect } from "../search/SearchBox";
import { SearchRegion } from "../regions/Regions";
import { RailButtons, OpenToolPanel } from "../regions/rail/ToolRail";
import { useCity } from "./useCity";
import { useBlockFocus } from "./useBlockFocus";
import { useBlockHistory } from "./useBlockHistory";
import { LensFilterPanel, useLensFilters } from "./lensFilters";
import { BlockLegend } from "./BlockLegend";
import { BlockOutline } from "./BlockOutline";
import { createScene, type LabelMode, type MapView } from "./scene";
import { matches } from "./geometry";
import { blocks as t } from "../strings/blocks";
import { FileList, InvestigationPanel, useInvestigation, type Page } from "./Investigation";
import { Flows, useFlow } from "./Flows";
import { AskAtlas, HeaderAsk, askShortcut } from "./AskAtlas";
import { usePanelFocus } from "./usePanelFocus";
import "./workspace.css";
import "./ask.css";

const pendingMatches = new Set<string>();

const icons = {
  Outline: "M5 3v18M5 6h5m-5 6h5m-5 6h5M11 4h9v4h-9zm0 6h9v4h-9zm0 6h9v4h-9z",
  Ask: "M3 20V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H7zM8 8h8M8 12h5",
  Flows: "M3 4h5v5H3zM16 15h5v5h-5zM8 6.5h7q4 0 4 4v2m-3-3 3 3 3-3M5 12v5h7m-3-3 3 3-3 3",
  Debug: "M12 3 2 20h20zM12 9v5m0 2v2",
  History: "M4 4v6h6M4 10a9 9 0 1 1 1 7M12 7v6l4 2",
  Learn: "M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14",
  Notes: "M5 3h14v14l-4 4H5zM9 8h6m-6 4h4m2 9v-5h4",
  Share: "M4 13v7h16v-7M12 3v12m-5-7 5-5 5 5",
};

export default function Workspace({
  repo,
  native,
}: {
  repo: { name: string; rootLabel: string; branch?: string | null };
  native: () => void;
}) {
  const { result, error, metrics, info, reload } = useCity(repo);
  const city = result?.city;
  const selection = useSelection(),
    lens = useLens(),
    mode = useMode(),
    theme = useActiveTheme(),
    tool = useOpenTool();
  const code = useCodeRequest(),
    search = useSearchOpen(),
    index = useIndex();
  const [page, setPage] = useState<Page>();
  const [labels, setLabels] = useState<LabelMode>("Auto");
  const [filter, setFilter] = useState("");
  const [seen, setSeen] = useState(new Set<string>());
  const [failure, fail] = useState(false);
  const lastView = useRef<MapView | undefined>(undefined);
  const map = useRef<HTMLDivElement>(null),
    scene = useRef<ReturnType<typeof createScene> | null>(null);
  const expected = useRef("");
  const { active, preview: hovered, find, highlighted, files, failed } = useBlockFocus(city);
  const filters = useLensFilters({ repo, city, total: result?.total, lens, theme, selectedId: active });
  // A metrics refresh must not briefly reveal excluded files or allow picks.
  const matched = filters.loading ? pendingMatches : filters.matched;
  const hiddenSelection = !!(active && matched && !matched.has(active));
  const preview = hovered && matched && !matched.has(hovered) ? undefined : hovered;
  const current = active ? city?.byId.get(active) : undefined;
  const [quickAsk, setQuickAsk] = useState(false);
  const askOpener = useRef<HTMLElement | null>(null);
  function show(next?: Page) {
    setQuickAsk(false);
    closeTool();
    setPage(next);
  }
  const asking = page === "Ask" && !tool;
  const trigger = useRef<HTMLButtonElement>(null);
  // SearchKey owns Ctrl/Cmd K. Capture only the shifted chord, including
  // while the ordinary search results or a code editor have focus.
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.defaultPrevented || event.isComposing || event.altKey || !event.shiftKey ||
          !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "k") return;
      event.preventDefault();
      event.stopPropagation();
      const active = document.activeElement;
      if (active?.closest(".bw-header-ask")) {
        active.closest(".bw-header-ask")?.querySelector("textarea")?.focus();
        return;
      }
      askOpener.current = active instanceof HTMLElement && active !== document.body &&
        !active.closest(".region-search") ? active : null;
      setSearchOpen(false);
      setPage((p) => p === "Ask" ? undefined : p);
      setQuickAsk(true);
    }
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => {
    if (search) setQuickAsk(false);
  }, [search]);
  function cancelQuickAsk() {
    setQuickAsk(false);
    const target = askOpener.current;
    (target?.isConnected ? target : trigger.current)?.focus();
  }
  const [previous, setPrevious] = useState<{ id?: string; view: MapView }>();
  const investigation = useInvestigation(repo.rootLabel, city, current, show, {
    open: asking && !search && !failure && !error && index.phase === "ready",
    partial: !!result && result.total > result.city.blocks.length,
    select(id) {
      if (id !== active && scene.current) setPrevious({ id: active, view: scene.current.saveView() });
      select(id, true);
    },
  });
  const { submit, answer: { items: hits } } = investigation;
  const flow = useFlow(city, page === "Flows" && !tool, (id) => select(id, true));
  const { path } = flow;
  const pane = usePanelFocus(tool ?? page, show, trigger);
  function inspectResult(id: string) {
    // The result button unmounts as the inspector opens. Give the focus
    // manager a persistent return target, even on wide screens.
    trigger.current?.focus();
    select(id);
  }
  function closeAsk() {
    show();
    trigger.current?.focus();
  }
  function backFromAsk() {
    if (!previous) return;
    investigation.cancelNavigation();
    if (previous.id && city?.byId.has(previous.id)) select(previous.id, true);
    else {
      expected.current = "";
      void api.clearSelection();
      scene.current?.restore(previous.view);
    }
    setPrevious(undefined);
  }
  function toggle(next: Page) {
    if (!tool && page === next) return show();
    if (next === "Learn") return submit({ action: "start" }, next);
    if (next === "History") return submit({ action: "history" }, next);
    if (next === "Debug") investigation.review(false);
    show(next);
  }
  function select(id: string, stay = false) {
    if (!stay) show("Inspect");
    expected.current = id;
    void api.select(id).catch(() => {
      expected.current = "";
      investigation.missing();
    });
    const b = city?.byId.get(id);
    if (b && (!matched || matched.has(b.id))) scene.current?.center(b);
  }
  const navigate = useBlockHistory(city, active, select);
  const onSearchCommit = useSearchReselect(selection?.id, () => {
    if (current && !hiddenSelection) scene.current?.center(current);
    show("Inspect");
  });
  const restoreFocus = useRef<string | undefined>(undefined);
  const onNavigate = useRef(navigate);
  onNavigate.current = navigate;
  const onPick = useRef(select);
  onPick.current = select;
  useEffect(() => {
    if (!city?.blocks.length || !map.current) return;
    try {
      const instance = createScene(
        map.current,
        city,
        (id) => onPick.current(id),
        (ids) =>
          setSeen((old) => (old.size === ids.size && Array.from(old).every((id) => ids.has(id)) ? old : ids)),
        () => fail(true),
        lastView.current,
        () => {
          investigation.cancelNavigation();
          void api.clearSelection();
        },
        (delta) => onNavigate.current(delta),
      );
      scene.current = instance;
      if (restoreFocus.current) instance.focus(restoreFocus.current);
      return () => {
        restoreFocus.current = instance.focusKey();
        lastView.current = instance.saveView();
        instance.dispose();
        scene.current = null;
      };
    } catch {
      fail(true);
    }
  }, [city]);
  // Collect control bounds on layout changes only, never in the frame loop.
  useEffect(() => {
    const stage = map.current?.parentElement;
    const instance = scene.current;
    if (!stage || !instance) return;
    const controls = Array.from(stage.querySelectorAll<HTMLElement>(
      ":scope > :is(.bw-legend, .bw-dock, .bw-view, .bw-map-filter)",
    ));
    function measure() {
      instance?.reserve(controls.map((el) =>
        new DOMRect(el.offsetLeft, el.offsetTop, el.offsetWidth, el.offsetHeight)));
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(stage);
    for (const el of controls) observer.observe(el);
    return () => observer.disconnect();
  }, [city, failure, error, filters.editing, page, tool]);
  const route = useMemo(() => (page === "Flows" && !tool ? path.map((b) => b.id) : []), [path, page, tool]);
  const routeConfidence = useMemo(() => path.map((stop) => stop.confidence), [path]);
  const filtered = useMemo(() => {
    if (!city || (page !== "Files" && page !== "Outline")) return [];
    const eligible = matched || page === "Files"
      ? city.blocks.filter((b) => (!matched || matched.has(b.id)) && (page !== "Files" || seen.has(b.id)))
      : city.blocks;
    return matches(eligible, filter);
  }, [city, seen, filter, page, matched]);
  const lit = useMemo(() => {
    if (route.length) return new Set<string>();
    if (!tool && page && ["Ask", "Learn", "History"].includes(page))
      return new Set(hits.map(find).filter((id): id is string => !!id && (!matched || matched.has(id))));
    if (!tool && filter && (page === "Outline" || page === "Files"))
      return new Set(filtered.map((b) => b.id));
    return matched ? new Set([...highlighted].filter((id) => matched.has(id))) : highlighted;
  }, [route, hits, find, page, tool, filtered, filter, highlighted, matched]);
  const connections = useMemo(() => {
    if (hiddenSelection) return undefined;
    if (!matched || !files) return files;
    return {
      ...files,
      incoming: new Set([...files.incoming].filter((id) => matched.has(id))),
      outgoing: new Set([...files.outgoing].filter((id) => matched.has(id))),
    };
  }, [files, matched, hiddenSelection]);
  const focus = route.length || lit.size || preview ? undefined : connections;
  useEffect(() => {
    scene.current?.paint({ selection: active, flat: mode === "2d", labels, metrics, matched, route, routeConfidence, lit, preview, ...focus });
  }, [city, active, mode, labels, metrics, matched, route, routeConfidence, lit, preview, focus]);
  useEffect(() => {
    scene.current?.preview(preview);
  }, [city, preview]);
  useEffect(() => {
    if (!selection) return;
    if (expected.current !== selection.id) show("Inspect");
    expected.current = "";
    const b = active && city?.byId.get(active);
    if (b && !hiddenSelection) scene.current?.center(b);
  }, [selection?.id]);
  useEffect(() => {
    if (code) show("Inspect");
  }, [code]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || search || e.target instanceof HTMLSelectElement ||
        (e.target instanceof HTMLElement && e.target.isContentEditable)) return;
      if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        e.preventDefault();
        navigate(e.key === "ArrowLeft" ? -1 : 1);
        return;
      }
      if ((e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) && e.key !== "Escape") return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        show("Files");
      }
      if (e.key === "2" && !e.altKey && !e.ctrlKey && !e.metaKey && !e.repeat) {
        e.preventDefault();
        void api.setMode(mode === "3d" ? "2d" : "3d");
      }
      if (e.key === "Escape" && !tool && !page && selection) {
        e.preventDefault();
        void api.clearSelection();
      }
      if (e.key === "Escape" && (tool || page)) {
        e.preventDefault();
        if (page === "Ask" && !tool) closeAsk();
        else show();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [tool, page, search, mode, navigate, selection]);

  const title = tool || !page ? t.tools : asking ? t.ask : t.pages[page];
  return (
    <main className="bw overlay" data-panel>
      <header>
        <strong>
          <svg viewBox="0 0 24 22" width="23" aria-hidden="true">
            <path fill="currentColor" d="M0 21 12 0l2 3L4 21zm7 0 8-15 9 15h-4l-5-9-4 9zm6 0 2-4 2 4z" />
          </svg>
          {t.brand}
        </strong>
        <span title={repo.name}>
          {repo.name}　{repo.branch}
        </span>
        <SearchRegion open={search}>
          <div hidden={quickAsk && !search}>
            <SearchBox onCommit={onSearchCommit} />
          </div>
          {quickAsk && !search && (
            <div className="bw-ask-slot">
              <HeaderAsk state={investigation} cancel={cancelQuickAsk} close={() => setQuickAsk(false)} />
            </div>
          )}
        </SearchRegion>
        <SearchKey />
        <button data-search-fallback onClick={native}>{t.nativeMap}</button>
        <button onClick={() => void api.setTheme(theme === "night" ? "blueprint" : "night")}>
          {theme === "night" ? t.light : t.dark}
        </button>
      </header>
      <div className="bw-body">
        <nav aria-label={t.workspace}>
          {(Object.keys(icons) as (keyof typeof icons)[]).map((n) => (
            <button key={n} aria-pressed={page === n && !tool} onClick={() => toggle(n)}
              ref={n === "Ask" ? trigger : undefined}
              aria-label={n === "Ask" ? t.pages.Ask : undefined}
              aria-keyshortcuts={n === "Ask" ? "Control+Shift+K Meta+Shift+K" : undefined}
              title={n === "Ask" ? t.ask + " · " + t.headerAsk + " · " + askShortcut : undefined}>
              <svg
                width="20"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                aria-hidden="true"
              >
                <path d={icons[n]} />
              </svg>
              {t.pages[n]}
            </button>
          ))}
        </nav>
        {(page || tool) && (
          <aside ref={pane} className={asking ? "bw-pane bw-ask-pane" : "bw-pane"} aria-label={title}>
            <div className="bw-heading">
              <b>{title}</b>
              <button
                aria-label={t.close}
                onClick={asking ? closeAsk : () => show()}
                onKeyDown={(event) => {
                  // At narrow widths Inspect takes focus after the first Enter.
                  if (page === "Inspect" && event.key === "Enter" && !event.repeat &&
                      scene.current?.zoomEntered(event.timeStamp)) {
                    event.preventDefault();
                    show();
                  }
                }}
              >
                ×
              </button>
            </div>
            {tool ? (
              <div className="region-tool-panel">
                {tool === "lenses" ? <LensFilterPanel filters={filters} /> : <OpenToolPanel />}
              </div>
            ) : page === "Ask" ? (
              <AskAtlas state={investigation} context={current?.path} pick={inspectResult}
                back={previous && previous.id !== active ? backFromAsk : undefined}
                backLabel={previous?.id ? t.askBack : t.askReturn} />
            ) : page === "Inspect" ? (
              <div className="inspector-body">
                <Inspector />
              </div>
            ) : (
              <div className="bw-content">
                {page === "Outline" || page === "Files" ? (
                  <>
                    <input
                      className="bw-filter"
                      placeholder={t.filter}
                      aria-label={t.filterLabel}
                      value={filter}
                      onChange={(e) => setFilter(e.target.value)}
                    />
                    <p>{t.files(filtered.length)}</p>
                    {page === "Outline" ? (
                      <BlockOutline files={filtered} metrics={metrics} heightMeans={info?.heightMeans}
                        incoming={connections?.incoming} outgoing={connections?.outgoing} pick={select} />
                    ) : <FileList items={filtered} pick={select} />}
                  </>
                ) : page === "Flows" ? (
                  <Flows flow={flow} city={city} selected={current?.path} />
                ) : page ? (
                  <InvestigationPanel
                    page={page}
                    state={investigation}
                    pick={select}
                    file={selection?.kind === "file" ? selection : null}
                    path={path}
                    inspect={current ? () => show("Inspect") : undefined}
                  />
                ) : null}
              </div>
            )}
          </aside>
        )}
        <section className="bw-map" aria-label={t.map}>
          <div className="bw-stage">
            <div className="bw-canvas" ref={map} />
            <div className="bw-dock">
              <button aria-pressed={page === "Inspect" && !tool} onClick={() => toggle("Inspect")}>
                {t.pages.Inspect}
              </button>
              <RailButtons />
            </div>
            <div className="bw-view">
              <select title={t.labels} aria-label={t.labels} value={labels}
                onChange={(e) => setLabels(e.target.value as LabelMode)}>
                {Object.entries(t.labelModes).map(([id, label]) => (
                  <option key={id} value={id}>{label}</option>
                ))}
              </select>
              <button onClick={() => void api.setMode(mode === "3d" ? "2d" : "3d")}>
                {mode === "3d" ? t.mode["2d"] : t.mode["3d"]}
              </button>
              <button onClick={() => scene.current?.center()}>{t.fit}</button>
              <button aria-label={t.zoomOut} onClick={() => scene.current?.zoom(1 / 1.5)}>−</button>
              <button aria-label={t.zoomIn} onClick={() => scene.current?.zoom(1.5)}>+</button>
            </div>
            {filters.editing && (
              <div className="bw-map-filter">
                <button
                  title={filters.summary}
                  aria-label={tool === "lenses" ? t.closeFilter : t.editFilter}
                  aria-expanded={tool === "lenses"}
                  aria-describedby="bw-filter-count bw-filter-status"
                  onClick={() => toggleTool("lenses")}
                >
                  <svg width="16" height="16" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.6"
                    strokeLinejoin="round" aria-hidden="true">
                    <path d="M2 3h16l-6 7v5l-4 2v-7z" />
                  </svg>
                  <strong id="bw-filter-count" role="status">{filters.matched ? t.matchCount(filters.matched.size, filters.mapped)
                    : filters.active ? t.filterPending : t.finishFilter}</strong>
                  <span id="bw-filter-status">{hiddenSelection && !filters.loading ? t.selectionHidden
                    : filters.unknown ? t.missingMeasures(filters.unknown) : filters.summary}</span>
                </button>
                <button aria-label={t.clearMapFilter} onClick={() => {
                  const target = pane.current?.querySelector("button") ??
                    map.current?.parentElement?.querySelector<HTMLButtonElement>('[data-tool="lenses"]');
                  target?.focus();
                  filters.clear();
                }}>{t.clear}</button>
              </div>
            )}
            {city && !failure && !error && (
              <BlockLegend info={info} files={focus} failed={failed} busy={!metrics} filtered={!!matched} />
            )}
            {(failure || error || !city?.blocks.length) && (
              <div className="bw-error" role="status">
                {failure ? t.webGLFailed : error || (!city ? t.loading(t.phase[index.phase]) : t.empty)}
                {error && <button onClick={reload}>{t.retry}</button>}
                <button onClick={native}>{t.useNative}</button>
              </div>
            )}
          </div>
          <footer>
            <span>
              {result ? t.fileCount(result.city.blocks.length, result.total) : t.phase[index.phase]}
            </span>
            <span title={current ? current.path : ""}>
              {current
                ? current.path
                : selection?.path
                  ? t.outside(selection.path)
                  : t.controls}
            </span>
            <button onClick={() => toggle("Files")} aria-pressed={page === "Files"}>
              {t.fileShortcut}
            </button>
            <button onClick={() => toggle("Flows")}>{t.pages.Flows} →</button>
            <span>{t.lens[lens]}</span>
          </footer>
        </section>
      </div>
    </main>
  );
}
