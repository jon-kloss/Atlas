import { useEffect, useMemo, useRef, useState } from "react";
import { api, type NodeRef } from "../api/client";
import {
  useSelection,
  useCodeRequest,
  useSearchOpen,
  useIndex,
  useLayoutGeneration,
  useLinks,
  useLens,
  useMode,
  useActiveTheme,
  useOpenTool,
  useTimeWindow,
} from "../state/selectors";
import { closeTool } from "../state/store";
import { Inspector } from "../inspector/Inspector";
import { SearchBox, SearchKey } from "../search/SearchBox";
import { SearchRegion } from "../regions/Regions";
import { RailButtons, OpenToolPanel } from "../regions/rail/ToolRail";
import { rankedRowsOf } from "../inspector/overview";
import { createScene, type LabelMode, type MapView } from "./scene";
import { layoutCity, matches, type City } from "./geometry";
import { answerFor, extractReferences, suggestions, type Item } from "./answers";
import { pageSize, pathDescription } from "./flow";
import "./workspace.css";

type Page = "Outline" | "Flows" | "Notes" | "Ask" | "Inspect" | "Files" | "Learn" | "Debug" | "History" | "Share";
type PinnedNote = Item & { text: string };
const sessionNotes = new Map<string, PinnedNote[]>();
const icons = {
  Outline: "M5 3v18M5 6h5m-5 6h5m-5 6h5M11 4h9v4h-9zm0 6h9v4h-9zm0 6h9v4h-9z",
  Flows: "M3 4h5v5H3zM16 15h5v5h-5zM8 6.5h7q4 0 4 4v2m-3-3 3 3 3-3M5 12v5h7m-3-3 3 3-3 3",
  Debug: "M12 3 2 20h20zM12 9v5m0 2v2",
  History: "M4 4v6h6M4 10a9 9 0 1 1 1 7M12 7v6l4 2",
  Learn: "M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14",
  Notes: "M5 3h14v14l-4 4H5zM9 8h6m-6 4h4m2 9v-5h4",
  Share: "M4 13v7h16v-7M12 3v12m-5-7 5-5 5 5",
  Ask: "M4 4h16v13H9l-5 4zM8 9h8m-8 4h5",
};
const number = (n: number) => n.toLocaleString("en-US");

function useCity() {
  const measures = useLinks().measuresCurrent;
  const generation = useLayoutGeneration(),
    phase = useIndex().phase,
    lens = useLens(),
    window = useTimeWindow();
  const [result, setResult] = useState<{ city: City; total: number }>();
  const [error, setError] = useState("");
  const [heat, setHeat] = useState<Map<string, number>>();
  const [retry, refresh] = useState(0);
  useEffect(() => {
    if (phase !== "ready") return;
    let current = true;
    setError("");
    api.listRankedFiles(null, "size", true).then(
      (frame) => {
        if (current) setResult({ city: layoutCity(rankedRowsOf(frame)), total: frame.meta.total });
      },
      () => {
        if (current) setError("Atlas could not load the indexed files.");
      },
    );
    return () => {
      current = false;
    };
  }, [generation, phase, retry]);
  useEffect(() => {
    setHeat(undefined);
    if (!result || lens === "structure" || lens === "size") return;
    let current = true;
    api.listRankedFiles(null, lens, true).then(
      (frame) => {
        if (current) setHeat(new Map(frame.rows.map((row) => [row.id, row.value])));
      },
      () => {
        if (current) setError("This lens is unavailable. Try Structure.");
      },
    );
    return () => {
      current = false;
    };
  }, [lens, window, result, measures]);
  return { result, error, heat, reload: () => refresh((i) => i + 1) };
}

function FileList({ items, pick }: { items: Item[]; pick: (id: string) => void }) {
  const [limit, more] = useState(80);
  return (
    <>
      {items.slice(0, limit).map((b) => (
        <button
          className="bw-row"
          key={b.id + ":" + b.line + ":" + b.detail}
          title={b.path}
          onClick={() => {
            pick(b.id);
            if (b.line) void api.showCode(b.id, b.line);
          }}
        >
          <b>{b.detail || b.path.split("/").at(-1)}</b>
          <small>
            {b.path}
            {b.line ? " · L" + b.line : ""}
          </small>
        </button>
      ))}
      {items.length > limit && (
        <button onClick={() => more(limit + 80)}>Show more ({number(items.length - limit)})</button>
      )}
    </>
  );
}

export default function Workspace({
  repo,
  native,
}: {
  repo: { name: string; rootLabel: string; branch?: string | null };
  native: () => void;
}) {
  const { result, error, heat, reload } = useCity();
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
  const [filter, setFilter] = useState(""),
    [question, ask] = useState(""),
    [answer, reply] = useState("");
  const [hits, setHits] = useState<Item[]>([]),
    [seen, setSeen] = useState(new Set<string>());
  const [input, paste] = useState(""),
    [diff, review] = useState(false),
    [exportStatus, report] = useState("");
  const [failure, fail] = useState(false);
  const [from, source] = useState(""),
    [to, target] = useState("");
  const [path, setPath] = useState<Item[]>([]),
    [message, explain] = useState(""),
    [step, jump] = useState(0),
    [playing, play] = useState(false);
  const [notes, updateNotes] = useState<PinnedNote[]>(() => sessionNotes.get(repo.rootLabel) ?? []),
    [note, draft] = useState("");
  const lastView = useRef<MapView | undefined>(undefined);
  const map = useRef<HTMLDivElement>(null),
    scene = useRef<ReturnType<typeof createScene> | null>(null);
  const ticket = useRef(0),
    traceTicket = useRef(0),
    expected = useRef("");
  const active =
    selection?.kind === "symbol" ? city?.blocks.find((b) => b.path === selection.path)?.id : selection?.id;
  const current = active ? city?.byId.get(active) : undefined;
  function show(next?: Page) {
    closeTool();
    setPage(next);
    play(false);
  }
  function toggle(next: Page) {
    if (!tool && page === next) return show();
    if (next === "Learn") return void query("Where should I start?", next);
    if (next === "History") return void query("Why is this here?", next);
    if (next === "Debug") review(false);
    show(next);
  }
  function select(id: string, stay = false) {
    if (!stay) show("Inspect");
    expected.current = id;
    void api.select(id).catch(() => {
      expected.current = "";
      reply("The selected file is no longer indexed.");
      show("Ask");
    });
    const b = city?.byId.get(id);
    if (b) scene.current?.center(b);
  }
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
      );
      scene.current = instance;
      return () => {
        lastView.current = instance.saveView();
        instance.dispose();
        scene.current = null;
      };
    } catch {
      fail(true);
    }
  }, [city]);
  const route = useMemo(() => (page === "Flows" && !tool ? path.map((b) => b.id) : []), [path, page, tool]);
  const filtered = useMemo(() => {
    if (!city || (page !== "Files" && page !== "Outline")) return [];
    const all = page === "Files" ? city.blocks.filter((b) => seen.has(b.id)) : city.blocks;
    return matches(all, filter);
  }, [city, seen, filter, page]);
  const lit = useMemo(
    () =>
      new Set(
        tool
          ? []
          : page && ["Ask", "Learn", "History"].includes(page)
            ? hits.map((h) => h.id)
            : filter && (page === "Outline" || page === "Files")
              ? filtered.map((b) => b.id)
              : [],
      ),
    [hits, page, tool, filtered, filter],
  );
  useEffect(() => {
    scene.current?.paint({ selection: active, flat: mode === "2d", labels, heat, route, lit });
  }, [city, active, mode, labels, heat, route, lit]);
  useEffect(() => {
    if (!selection) return;
    if (expected.current !== selection.id) show("Inspect");
    expected.current = "";
    const b = active && city?.byId.get(active);
    if (b) scene.current?.center(b);
  }, [selection?.id]);
  useEffect(() => {
    if (code) show("Inspect");
  }, [code]);
  useEffect(() => {
    if (tool) play(false);
  }, [tool]);
  useEffect(() => {
    if (!playing) return;
    const timer = setTimeout(() => {
      if (step >= path.length - 1) play(false);
      else {
        jump(step + 1);
        onPick.current(path[step + 1].id, true);
      }
    }, 3000);
    return () => clearTimeout(timer);
  }, [playing, step, path]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.target instanceof HTMLTextAreaElement || search) return;
      if (e.target instanceof HTMLInputElement && (e.key !== "Escape" || page !== "Files")) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        show("Files");
      }
      if (e.key === "Escape" && (tool || page)) {
        e.preventDefault();
        show();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [tool, page, search]);

  async function query(text: string, destination: Page = "Ask") {
    const q = text.trim(),
      mine = ++ticket.current;
    if (q === "Trace a stack" || q === "Review a diff") {
      review(q === "Review a diff");
      paste("");
      show("Debug");
      return;
    }
    if (q === "Write this down") {
      draft(answer);
      show("Notes");
      return;
    }
    show(destination);
    setHits([]);
    reply("Checking the local index…");
    if (!city || !q) return reply("Find a file, list the largest files or ask what depends on your selection.");
    try {
      const result = await answerFor(city, current || undefined, q);
      if (mine === ticket.current) {
        reply(result.title);
        setHits(result.items);
      }
    } catch {
      if (mine === ticket.current)
        reply("This information is unavailable in the current index. Check the repository and try again.");
    }
  }
  async function exportBrief() {
    const rows = [
      ...notes.map((n) => ["Note", n.path, n.text]),
      ...path.map((n, i) => ["Dependency", n.path, String(i + 1)]),
      ...hits.map((h) => ["Result", h.path, h.detail || answer]),
    ];
    try {
      const saved = await api.exportList(
        { name: "atlas-investigation", columns: ["Kind", "Path", "Detail"], rows },
        "json",
      );
      report(saved ? "Exported " + saved.rows + " rows." : "Export cancelled.");
    } catch {
      report("Could not export. Choose a writable folder.");
    }
  }
  function resetPath() {
    ++traceTicket.current;
    play(false);
    jump(0);
    setPath([]);
    explain("");
  }
  async function trace() {
    const mine = ++traceTicket.current;
    play(false);
    setPath([]);
    explain("Checking dependencies…");
    const resolve = (s: string) => city?.blocks.find((b) => b.path === s);
    const a = resolve(from),
      b = resolve(to);
    if (!a || !b || a === b) return explain("Choose two different files from the repository.");
    try {
      const r = await api.getPathsBetween(a.id, b.id, 1, false);
      if (mine !== traceTicket.current) return;
      const stops = r.rows.filter((s) => s.group === r.rows[0]?.group).sort((a, b) => a.count - b.count);
      setPath(stops);
      jump(0);
      explain(pathDescription(r.meta.summary.query === "paths" ? r.meta.summary.direction : "none", stops.length));
      if (stops.length) select(stops[0].id, true);
    } catch {
      if (mine === traceTicket.current) explain("Paths are unavailable until links are indexed.");
    }
  }
  const offset = Math.floor(step / pageSize) * pageSize;
  function visit(index: number) {
    play(false);
    jump(index);
    select(path[index].id, true);
  }
  function fileOptions(value: string) {
    if (!city) return null;
    return matches(city.blocks, value)
      .slice(0, 100)
      .map((b) => <option key={b.id} value={b.path} />);
  }
  const noteFile = selection?.kind === "file" ? selection : null;
  function addNote(file: NodeRef) {
    if (!note.trim()) return;
    const updated = [{ id: file.id, path: file.path || file.name, text: note.trim() }, ...notes];
    sessionNotes.set(repo.rootLabel, updated);
    updateNotes(updated);
    draft("");
  }
  const title = tool ? "" : page === "Files" ? "Files in view" : page === "Ask" ? "Ask Atlas" : page;
  return (
    <main className="bw overlay" data-panel>
      <header>
        <strong>
          <svg viewBox="0 0 24 22" width="23" aria-hidden="true">
            <path fill="currentColor" d="M0 21 12 0l2 3L4 21zm7 0 8-15 9 15h-4l-5-9-4 9zm6 0 2-4 2 4z" />
          </svg>
          Atlas
        </strong>
        <span title={repo.name}>
          {repo.name}　{repo.branch}
        </span>
        <SearchRegion open={search}>
          <SearchBox />
        </SearchRegion>
        <SearchKey />
        <button onClick={native}>Native map</button>
        <button onClick={() => void api.setTheme(theme === "night" ? "blueprint" : "night")}>
          {theme === "night" ? "Light" : "Dark"}
        </button>
      </header>
      <div className="bw-body">
        <nav aria-label="Workspace">
          {(Object.keys(icons) as (keyof typeof icons)[]).map((n) => (
            <button key={n} aria-pressed={page === n && !tool} onClick={() => toggle(n)}>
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
              {n}
            </button>
          ))}
        </nav>
        {(page || tool) && (
          <aside className="bw-pane" aria-label={title || "Map tools"}>
            <div className="bw-heading">
              <b>{title || "Map tools"}</b>
              <button aria-label="Close panel" onClick={() => show()}>
                ×
              </button>
            </div>
            {tool ? (
              <div className="region-tool-panel">
                <OpenToolPanel />
              </div>
            ) : page === "Inspect" ? (
              <div className="inspector-body">
                <Inspector />
              </div>
            ) : (
              <div className="bw-content">
                {page === "Outline" || page === "Files" ? (
                  <>
                    <input
                      autoFocus
                      placeholder="Filter paths…"
                      aria-label="Filter file paths"
                      value={filter}
                      onChange={(e) => setFilter(e.target.value)}
                    />
                    <p>{number(filtered.length)} files</p>
                    <FileList items={filtered} pick={select} />
                  </>
                ) : page === "Debug" ? (
                  <>
                    <button aria-pressed={!diff} onClick={() => review(false)}>
                      Stack trace
                    </button>
                    <button aria-pressed={diff} onClick={() => review(true)}>
                      Review diff
                    </button>
                    <p>
                      Paste {diff ? "a unified diff" : "a stack trace with file:line locations"}. Atlas matches
                      paths locally. Only indexed files can be opened.
                    </p>
                    <textarea value={input} aria-label="Pasted evidence" onChange={(e) => paste(e.target.value)} />
                    <button
                      className="bw-primary"
                      disabled={!input.trim()}
                      onClick={() => {
                        if (!city) return;
                        ++ticket.current;
                        const refs = extractReferences(city, input, diff);
                        reply(
                          refs.length +
                            " indexed files matched. " +
                            (diff
                              ? "Review their current contents and check dependants."
                              : "Choose a frame to open the cited line."),
                        );
                        setHits(refs);
                        show("Ask");
                      }}
                    >
                      Locate files
                    </button>
                  </>
                ) : page === "Share" ? (
                  <>
                    <p>
                      Export the current path, investigation results and notes as a local JSON file. Nothing is
                      uploaded.
                    </p>
                    <p>
                      {path.length} stops · {hits.length} results · {notes.length} notes
                    </p>
                    <button
                      className="bw-primary"
                      onClick={exportBrief}
                      disabled={!path.length && !hits.length && !notes.length}
                    >
                      Export investigation
                    </button>
                    <p role="status">{exportStatus}</p>
                  </>
                ) : page === "Ask" || page === "Learn" || page === "History" ? (
                  <>
                    <p>Local index · No model connected. Answers use file paths and measured dependencies.</p>
                    <p role="status">{answer}</p>
                    <FileList items={hits} pick={select} />
                    {page === "Ask" && <h3>Explore the index</h3>}
                    {page === "Ask" &&
                      [...suggestions, "Largest files", "Show imports"].map((q) => (
                        <button
                          key={q}
                          onClick={() => {
                            ask(q);
                            void query(q);
                          }}
                        >
                          {q}
                        </button>
                      ))}
                    {page === "History" && current && (
                      <button onClick={() => show("Inspect")}>Open inspector →</button>
                    )}
                  </>
                ) : page === "Notes" ? (
                  <>
                    <p>Private to this session · {noteFile?.name ?? "Select a file first"}</p>
                    <textarea
                      placeholder="Leave a note on this file"
                      aria-label="Note"
                      value={note}
                      onChange={(e) => draft(e.target.value)}
                    />
                    <button disabled={!noteFile || !note.trim()} onClick={() => noteFile && addNote(noteFile)}>
                      Pin note
                    </button>
                    {notes.map((n, i) => (
                      <button key={i} className="bw-row" onClick={() => select(n.id)}>
                        {n.text}
                        <small>{n.path}</small>
                      </button>
                    ))}
                  </>
                ) : (
                  <>
                    <p>
                      Trace a dependency between two files. A path describes indexed links, not runtime execution.
                    </p>
                    <datalist id="block-from">{fileOptions(from)}</datalist>
                    <datalist id="block-to">{fileOptions(to)}</datalist>
                    <label>
                      From
                      <input
                        list="block-from"
                        value={from}
                        onChange={(e) => {
                          source(e.target.value);
                          resetPath();
                        }}
                      />
                    </label>
                    {current && (
                      <button
                        onClick={() => {
                          source(current.path);
                          resetPath();
                        }}
                      >
                        Use selected file as start
                      </button>
                    )}
                    <label>
                      To
                      <input
                        list="block-to"
                        value={to}
                        onChange={(e) => {
                          target(e.target.value);
                          resetPath();
                        }}
                      />
                    </label>
                    {current && (
                      <button
                        onClick={() => {
                          target(current.path);
                          resetPath();
                        }}
                      >
                        Use selected file as end
                      </button>
                    )}
                    <button className="bw-primary" onClick={trace}>
                      Trace path
                    </button>
                    <p role="status">{message}</p>
                    {path.length > pageSize && (
                      <div className="bw-steps">
                        <button disabled={!offset} onClick={() => visit(offset - pageSize)}>Previous stops</button>
                        <button disabled={offset + pageSize >= path.length} onClick={() => visit(offset + pageSize)}>Next stops</button>
                      </div>
                    )}
                    {path.slice(offset, offset + pageSize).map((b, i) => (
                      <button
                        className="bw-row"
                        key={offset + i}
                        aria-pressed={step === offset + i}
                        onClick={() => visit(offset + i)}
                      >
                        {offset + i + 1}　{b.path}
                      </button>
                    ))}
                    {path.length > 0 && (
                      <button
                        className="bw-primary"
                        onClick={() => {
                          if (!playing && step === path.length - 1) {
                            jump(0);
                            select(path[0].id, true);
                          }
                          play(!playing);
                        }}
                      >
                        {playing ? "Pause" : step > 0 && step < path.length - 1 ? "Resume" : "Play flow"}
                      </button>
                    )}
                  </>
                )}
              </div>
            )}
          </aside>
        )}
        <section className="bw-map" aria-label="Repository map">
          <div className="bw-top">
            <button onClick={() => scene.current?.center()}>Fit map</button>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void query(question);
              }}
            >
              <button type="button" onClick={() => toggle("Ask")}>
                Ask Atlas
              </button>
              <input
                aria-label="Ask Atlas"
                placeholder="Find a file or ask about dependencies…"
                value={question}
                onChange={(e) => ask(e.target.value)}
              />
              <button aria-label="Submit question">↑</button>
            </form>
            <select
              title="Map labels"
              aria-label="Map labels"
              value={labels}
              onChange={(e) => setLabels(e.target.value as LabelMode)}
            >
              {["Auto", "Files", "Folders", "Off"].map((label) => (
                <option key={label}>{label}</option>
              ))}
            </select>
            <button onClick={() => void api.setMode(mode === "3d" ? "2d" : "3d")}>
              {mode === "3d" ? "2D" : "3D"}
            </button>
          </div>
          <div className="bw-stage">
            <div className="bw-canvas" ref={map} />
            <div className="bw-dock">
              <button aria-pressed={page === "Inspect" && !tool} onClick={() => toggle("Inspect")}>
                Inspect
              </button>
              <RailButtons />
            </div>
            <div className="bw-zoom">
              <button aria-label="Zoom in" onClick={() => scene.current?.zoom(1.5)}>
                +
              </button>
              <button aria-label="Zoom out" onClick={() => scene.current?.zoom(1 / 1.5)}>
                −
              </button>
            </div>
            {(failure || error || !city?.blocks.length) && (
              <div className="bw-error" role="status">
                {failure
                  ? "WebGL is unavailable."
                  : error || (!city ? "Loading index · " + index.phase : "No indexed files.")}
                {error && <button onClick={reload}>Retry</button>}
                <button onClick={native}>Use native map</button>
              </div>
            )}
          </div>
          <footer>
            <span>
              {result
                ? number(result.city.blocks.length) +
                  (result.total > result.city.blocks.length ? " of " + number(result.total) + " largest" : "") +
                  " files"
                : index.phase}
            </span>
            <span title={current ? current.path : ""}>
              {current
                ? current.path
                : selection?.path
                  ? "Outside the current view · " + selection.path
                  : "Drag to pan · Scroll to zoom · Shift-drag to orbit"}
            </span>
            <button onClick={() => toggle("Files")} aria-pressed={page === "Files"}>
              Files in view　Ctrl F
            </button>
            <button onClick={() => toggle("Flows")}>Flows →</button>
            <span>{lens}</span>
          </footer>
        </section>
      </div>
    </main>
  );
}
