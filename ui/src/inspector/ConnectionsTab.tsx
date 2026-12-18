// The Connections tab (#448, SDD 6.5, 17.1): everything in and out of the
// selection, grouped by direction then kind, each row a jump to the code at
// the first site of the connection. Thousands of rows are possible, so only
// the rows in view are in the page. Possible connections are off until the
// toggle says otherwise (SDD 6.2).

import { useEffect, useMemo, useRef, useState } from "react";
import { api, type NodeRef } from "../api/client.ts";
import type { LinkRow, LinksFrame } from "../api/frame.ts";
import type { ExportTable } from "../api/bindings";
import { ExportChoices, type ExportChoice } from "../components/ExportButton";
import { visibleWindow } from "../regions/status/status.ts";
import { useLinks } from "../state/selectors.ts";
import { connectionsStrings as t, exporting } from "../strings.ts";
import type { CodeTarget } from "../code/CodeTab.tsx";
import { connectionsTogetherStrings as together } from "../strings/connections.ts";
import { buildItems, type ConnectionItem } from "./connections.ts";
import { formatCount } from "./overview.ts";

export const ROW_HEIGHT = 30;
export const VIEWPORT = 360;
/** At or below this many items every item is drawn. */
const PLAIN_LIMIT = 60;

/** The file and line a connection opens: its first code site, else the other end. */
export async function firstSite(selection: NodeRef, row: LinkRow): Promise<CodeTarget | null> {
  if (row.edgeKind == null) return null;
  const [src, dst] = row.direction === "in" ? [row.id, selection.id] : [selection.id, row.id];
  try {
    const sites = await api.getEdgeSites(src, dst, row.edgeKind);
    const s = sites.rows.find((r) => r.kind === "file" && r.line > 0);
    if (s) return { id: s.id, kind: "file", name: s.name, path: s.path, line: s.line };
  } catch (e) {
    console.error("atlas: could not read the sites of a connection", e);
  }
  return row.kind === "file" ? { id: row.id, kind: "file", name: row.name, path: row.path } : null;
}

interface State {
  id: string;
  frame: LinksFrame;
}

function useConnections(selection: NodeRef) {
  const links = useLinks();
  const id = selection.id;
  const hit = links.more || links.nodes.includes(id);
  // A change that touched this node, or the first load of the connections,
  // asks again; any other generation leaves the answer as it is.
  const key = `${id}/${hit ? links.generation : 0}/${links.phase === "off" ? "off" : "on"}`;
  const off = links.phase === "off";
  const [state, setState] = useState<State | null>(null);
  const [failed, setFailed] = useState(false);
  const [answered, setAnswered] = useState<string | null>(null);
  useEffect(() => {
    if (off) return;
    let live = true;
    api
      .getConnections(id)
      .then((frame) => {
        if (!live) return;
        setState({ id, frame });
        setFailed(false);
        setAnswered(key);
      })
      .catch((e: unknown) => {
        if (!live) return;
        console.error("atlas: could not load the connections", e);
        setState(null);
        setFailed(true);
        setAnswered(key);
      });
    return () => {
      live = false;
    };
  }, [key, id, off]);
  return { state, failed, pending: answered !== key && !off, off, updating: links.phase === "updating" };
}

function Item({ item, style, onPick }: { item: ConnectionItem; style?: React.CSSProperties; onPick: (r: LinkRow) => void }) {
  if (item.type === "direction") {
    return (
      <div role="listitem" className="connections-direction" style={style} data-testid="connections-direction">
        <h3>{t.direction[item.direction]}</h3>
        <span className="quiet">{t.files(formatCount(item.files), item.files)}</span>
      </div>
    );
  }
  if (item.type === "together") {
    return (
      <div role="listitem" className="connections-direction" style={style} data-testid="connections-together">
        <h3>{together.together}</h3>
        <span className="quiet">
          {t.files(formatCount(item.files), item.files)}, {together.togetherTimes(formatCount(item.times), item.times)}
        </span>
      </div>
    );
  }
  if (item.type === "group") {
    return (
      <div role="listitem" className="connections-group" style={style} data-testid="connections-group">
        <span>{t.kind[item.kind]}</span>
        <span className="quiet">
          {t.files(formatCount(item.files), item.files)}, {t.references(formatCount(item.references), item.references)}
        </span>
      </div>
    );
  }
  const r = item.row;
  const text = r.path || r.name;
  // No empty directory box: it would sit on its own baseline and lift the name (#566).
  const dir = text.slice(0, text.lastIndexOf("/") + 1);
  const base = text.slice(text.lastIndexOf("/") + 1);
  const kind = t.kind[r.edgeKind!];
  const confidence = t.confidence[r.confidence!];
  return (
    <div role="listitem" style={style}>
      <button
        type="button"
        className="connections-row"
        data-testid="connections-row"
        aria-label={t.rowLabel(text, kind, confidence, r.edgeKind === "changesWith" ? together.togetherTimes(formatCount(r.count), r.count) : t.references(formatCount(r.count), r.count))}
        onClick={() => onPick(r)}
      >
        <span className="connections-path" title={text}>
          {dir !== "" && (
            <span className="connections-dir" dir="auto">
              {dir}
            </span>
          )}
          <span className="connections-base" dir="auto">
            {base}
          </span>
        </span>
        <span className={`connections-confidence is-${r.confidence}`}>{confidence}</span>
        <span className="connections-count">{formatCount(r.count)}</span>
      </button>
    </div>
  );
}

interface Props {
  selection: NodeRef;
  /** Shows the code tab at the file and line. */
  onOpenCode: (target: CodeTarget) => void;
}

// Use the filtered, ordered list, including rows outside the scroll window.
// Changes together has no direction and has already been deduplicated here.
function connectionExports(selection: NodeRef, items: ConnectionItem[], limited: boolean): ExportChoice[] {
  const choice = (id: string, label: string): ExportChoice => ({
    id, label, limited,
    table: () => {
      const rows: ExportTable["rows"] = [];
      let group = "";
      for (const item of items) {
        if (item.type !== "row") {
          group = item.key;
        } else if (id === "all" || id === group) {
          const r = item.row;
          rows.push([
            selection.kind, selection.name, selection.path ?? "", item.direction ?? "",
            r.edgeKind ?? "", r.name, r.path, r.confidence ?? "", r.count,
          ]);
        }
      }
      return {
        name: id === "all" ? "connections" : `connections-${id.replace("/", "-")}`,
        columns: ["selectionKind", "selectionName", "selectionPath", "direction", "kind", "name", "path", "confidence", "count"],
        rows,
      };
    },
  });
  const groups = [choice("all", exporting.connections)];
  for (const item of items) {
    if (item.type === "group" && item.direction) {
      groups.push(choice(item.key, `${t.direction[item.direction]} · ${t.kind[item.kind]}`));
    } else if (item.type === "together") {
      groups.push(choice(item.key, together.together));
    }
  }
  return groups.length > 2 ? groups : groups.slice(0, 1);
}

export function ConnectionsTab({ selection, onOpenCode }: Props) {
  const { state, failed, pending, off, updating } = useConnections(selection);
  const [possible, setPossible] = useState(false);
  const [error, setError] = useState(false);
  const [scrollTop, setScrollTop] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const built = useMemo(() => buildItems(state?.frame.rows ?? [], possible), [state, possible]);
  // A new selection starts at the top.
  useEffect(() => {
    setScrollTop(0);
    setError(false);
    if (list.current) list.current.scrollTop = 0;
  }, [selection.id]);
  const stale = state != null && state.id !== selection.id;
  const pick = (r: LinkRow) => {
    if (stale) return;
    setError(false);
    void firstSite(selection, r).then((target) => (target ? onOpenCode(target) : setError(true)));
  };
  const { items } = built;
  const total = state?.frame.meta.total ?? 0;
  const sent = state?.frame.rows.length ?? 0;
  const choices = useMemo(() => connectionExports(selection, items, total > sent), [selection, items, total, sent]);
  return (
    <section
      className="connections"
      aria-label={t.regionLabel}
      aria-busy={pending}
      data-stale={stale ? "true" : undefined}
      onKeyDown={(e) => {
        // Esc in the list returns focus to the tab, never to the page body (#506).
        if (e.key !== "Escape" || e.defaultPrevented) return;
        const tabId = e.currentTarget.closest('[role="tabpanel"]')?.getAttribute("aria-labelledby");
        const tab = tabId ? document.getElementById(tabId) : null;
        if (!tab) return;
        e.preventDefault();
        e.stopPropagation();
        tab.focus();
      }}
    >
      <div className="connections-bar">
        {!off && (
          <label className="connections-toggle">
            <input
              type="checkbox"
              checked={possible}
              onChange={(e) => {
                setPossible(e.currentTarget.checked);
                setScrollTop(0);
                if (list.current) list.current.scrollTop = 0;
              }}
              data-testid="connections-possible"
            />
            {t.showPossible}
          </label>
        )}
        {!off && !possible && built.hiddenPossible > 0 && (
          <span className="quiet" data-testid="connections-hidden">
            {t.possibleHidden(formatCount(built.hiddenPossible))}
          </span>
        )}
        {updating && <span className="quiet">{t.updating}</span>}
      </div>
      {off && <p className="quiet">{t.notReady}</p>}
      {failed && !pending && <p className="quiet">{t.failed}</p>}
      {pending && state == null && !off && <p className="quiet">{t.loading}</p>}
      {state != null && items.length === 0 && !failed && <p className="quiet">{t.none}</p>}
      {error && <p className="quiet" role="alert">{t.openFailed}</p>}
      {items.length > 0 && !stale && !pending && !off && (
        <ExportChoices key={`${selection.id}/${possible}`} choices={choices} />
      )}
      {items.length > 0 && <Windowed items={items} scrollTop={scrollTop} setScrollTop={setScrollTop} list={list} onPick={pick} stale={stale} />}
      {total > sent && <p className="quiet">{t.partial(formatCount(sent), formatCount(total))}</p>}
    </section>
  );
}

function Windowed({
  items,
  scrollTop,
  setScrollTop,
  list,
  onPick,
  stale,
}: {
  items: readonly ConnectionItem[];
  scrollTop: number;
  setScrollTop: (n: number) => void;
  list: React.RefObject<HTMLDivElement | null>;
  onPick: (r: LinkRow) => void;
  stale: boolean;
}) {
  if (items.length <= PLAIN_LIMIT) {
    return (
      <div className={`connections-list${stale ? " is-stale" : ""}`} role="list" aria-label={t.listLabel} ref={list} data-testid="connections-list">
        {items.map((it) => (
          <Item key={it.key} item={it} onPick={onPick} />
        ))}
      </div>
    );
  }
  const win = visibleWindow(items.length, scrollTop, VIEWPORT, ROW_HEIGHT);
  return (
    <div
      className={`connections-list is-windowed${stale ? " is-stale" : ""}`}
      role="list"
      aria-label={t.listLabel}
      style={{ height: VIEWPORT }}
      tabIndex={0}
      ref={list}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      data-testid="connections-list"
    >
      <div style={{ height: win.height, position: "relative" }}>
        {items.slice(win.first, win.end).map((it, k) => (
          <Item
            key={it.key}
            item={it}
            onPick={onPick}
            style={{ position: "absolute", left: 0, right: 0, top: win.offset + k * ROW_HEIGHT, height: ROW_HEIGHT }}
          />
        ))}
      </div>
    </div>
  );
}
