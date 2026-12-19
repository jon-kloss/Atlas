// The search and command box (#466, SDD 10 "Search", SDD 17.1 "Top centre").
// Ctrl+K or Cmd+K opens it from anywhere in the page. Typing part of a name
// lists files and symbols (names on every keystroke, #424) and the commands
// whose name matches; the empty box lists recent searches and the
// landmarks. Moving through the list with the keys previews the row on the
// map (the hover highlight; the camera moves only when the node is off
// screen); Enter selects and flies there, or runs the command.
//
// Names and paths are repository text: inserted as text, never as HTML.
// Answers to an older query are dropped, so a slow answer never replaces a
// newer list.

import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { ApiFailure } from "../api/backend";
import { api, type Highlight, type NameHit, type Strength, type StrengthCounts, type TextColumn, type TextHit, type TopicHit } from "../api/client";
import { useLensInfos } from "../regions/lensInfo";
import { setSearchOpen, toggleTool, atlasStore, type AtlasStore } from "../state/store";
import { useHighlight, useIndex, useLinks, useMode, useRepo, useSearchOpen, useTheme } from "../state/selectors";
import { exporting, search as text } from "../strings";
import { ExportChoices, type ExportChoice } from "../components/ExportButton";
import { searchResults as results } from "../strings/search-results";
import { allCommands, matchCommands, type Command, type CommandContext } from "./commands";
import {
  addCounts,
  answerCount,
  buildGroups,
  buildTextGroups,
  flatRows,
  moveActive,
  NO_COUNT,
  rowNode,
  rowTarget,
  textCount,
  topicCount,
  type Count,
  type GroupId,
  type Move,
  type Row,
} from "./model";
import { STRENGTHS, filterText, filterTopic, getKeptLabel, isTopicQuery, keptLabel, nameLight, searchOwns, setKeptLabel, textLight, topicLight, type Light } from "./kept";
import { keptSet, noteLit, restoreKept } from "../state/litSet";
import { TextChips, TextRow } from "./TextHits";
import { TopicChips, TopicRow } from "./TopicHits";
import { classify, matchRuns } from "./query";
import { clearRecent, loadRecent, pageStorage, rememberRecent, repoKey, type KeyValue } from "./recent";
import "./search.css";

/** Name hits asked for per query: the back end's cap (`MAX_NAME_HITS`). */
export const NAME_LIMIT = 50;

type Status = "idle" | "loading" | "ok" | "noRepository" | "notReady" | "failed";

interface Answer {
  /** The query this answers. */
  query: string;
  status: Status;
  hits: NameHit[];
  truncated: boolean;
  total: number;
  totalCapped: boolean;
}

const IDLE: Answer = { query: "", status: "idle", hits: [], truncated: false, total: 0, totalCapped: false };

/** Text and topic hits asked for per query (the back end's caps). */
export const TEXT_LIMIT = 50;
export const TOPIC_LIMIT = 100;

interface Found<T> {
  query: string;
  status: Status;
  hits: T[];
  truncated: boolean;
  total: number;
  totalCapped: boolean;
  /** Topic answers only: matches per strength. */
  counts: StrengthCounts;
  notes: string[];
  topic: string | null;
}
const NO_COUNTS: StrengthCounts = { strong: 0, likely: 0, mentioned: 0 };
const none = <T,>(): Found<T> => ({
  query: "",
  status: "idle",
  hits: [],
  truncated: false,
  total: 0,
  totalCapped: false,
  counts: NO_COUNTS,
  notes: [],
  topic: null,
});

function failureStatus(e: unknown): Status {
  if (e instanceof ApiFailure) {
    if (e.error.code === "noRepository") return "noRepository";
    if (e.error.code === "notFound") return "notReady";
  }
  return "failed";
}

/** The plain message of a failed command that keeps the box open (#561). */
function commandMessage(e: unknown): string {
  if (e instanceof ApiFailure) return e.error.message;
  if (e instanceof Error) return e.message;
  return text.cmd.failed;
}

/** Is this key event the search shortcut, Ctrl+K or Cmd+K? */
export function isSearchKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">): boolean {
  return (e.key === "k" || e.key === "K") && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey;
}

function isMac(): boolean {
  return typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform ?? "");
}

/** The name with its matched characters marked; text nodes only. */
export function Marked({ value, matched }: { value: string; matched: readonly number[] }) {
  return (
    <>
      {matchRuns(value, matched).map((run, i) =>
        run.hit ? (
          <mark key={i} className="search-match">
            {run.text}
          </mark>
        ) : (
          <span key={i}>{run.text}</span>
        ),
      )}
    </>
  );
}

/**
 * Ctrl+K or Cmd+K anywhere in the page opens the box and focuses its field.
 * Capture phase, so the map's own key forwarding never sees the chord.
 * Mounted once per webview, whether the box is shown or not.
 */
export function SearchKey({ store = atlasStore }: { store?: AtlasStore }) {
  const highlight = useHighlight(store);
  const lit = useRef(highlight);
  lit.current = highlight;
  // Esc with the box closed puts the kept results out (#485), unless
  // something nearer already took the key. The set is cleared only while it
  // is the one the search kept: a blast radius lit since stays.
  useEffect(() => {
    const onEsc = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || store.getState().local.searchOpen) return;
      if (!searchOwns(lit.current)) return;
      setKeptLabel(null);
      noteLit(null);
      void api.clearHighlight().catch((err: unknown) => console.warn("atlas: could not clear the kept results", err));
    };
    window.addEventListener("keydown", onEsc);
    return () => window.removeEventListener("keydown", onEsc);
  }, [store]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!isSearchKey(e) || e.defaultPrevented) return;
      e.preventDefault();
      e.stopPropagation();
      setSearchOpen(true, store);
      // Already open: put the focus back in the field.
      const field = document.querySelector<HTMLInputElement>(".search-input");
      field?.focus();
      field?.select();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [store]);
  return null;
}

/**
 * The docked layout's way in (#466): a rail button that opens the box in
 * the rail column, with the shortcut beside its label.
 */
export function SearchButton({ store = atlasStore }: { store?: AtlasStore }) {
  const open = useSearchOpen(store);
  return (
    <button
      type="button"
      className="rail-tool"
      data-search-fallback
      aria-expanded={open}
      aria-keyshortcuts="Control+K Meta+K"
      // A press while open must not first close the box by taking its focus.
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => setSearchOpen(!open, store)}
    >
      <span className="rail-tool-icon">
        <SearchIcon />
      </span>
      <span className="rail-tool-label">{text.regionLabel}</span>
    </button>
  );
}

/**
 * The set the search kept (#521). A polite live region, mounted whether the
 * box is open or not, reads out the files lit: the number the legend gives.
 * With `visible` (the docked rail, whose webview has no legend) it also
 * shows the set's label, the files lit and Clear.
 */
export function KeptLine({ store = atlasStore, visible = false }: { store?: AtlasStore; visible?: boolean }) {
  const highlight = useHighlight(store);
  const kept: Highlight | null = highlight != null && searchOwns(highlight) ? highlight : null;
  // Read out once, when a Shift+Enter's set arrives; a later change of its
  // count (a live index update) is the legend's to show, not to announce.
  const [said, setSaid] = useState("");
  useEffect(() => {
    if (kept == null) setSaid("");
    else if (announceKept) {
      announceKept = false;
      setSaid(results.kept(kept.lit));
    }
  }, [kept]);
  return (
    <div className={`search-kept${visible ? " is-visible" : ""}`} data-testid="search-kept" data-active={kept ? "true" : "false"}>
      <p className="search-sr" role="status" aria-live="polite" aria-atomic="true">
        {said}
      </p>
      {visible && kept && (
        <div className="search-kept-line" role="group" aria-label={results.keptRail.region}>
          <span className="search-kept-label" title={kept.label}>
            {kept.label}
          </span>
          <span className="search-kept-count quiet">{results.keptRail.lit(kept.lit)}</span>
          <button
            type="button"
            className="search-kept-clear"
            aria-label={results.keptRail.clearLabel}
            onClick={() => {
              setKeptLabel(null);
              noteLit(null);
              void api.clearHighlight().catch((e: unknown) => console.warn("atlas: could not clear the kept results", e));
            }}
          >
            {results.keptRail.clear}
          </button>
        </div>
      )}
    </div>
  );
}

/** A Shift+Enter is waiting for its set: the kept line reads it out once (#521). */
let announceKept = false;

/** The query the box last held, for the page's life (#521). */
let lastQuery = "";
/** Tests start from an empty box. */
export function forgetLastQuery(): void {
  lastQuery = "";
}

/** What the box needs from outside; tests pass their own. */
export interface SearchDeps {
  store?: AtlasStore;
  storage?: KeyValue | null;
  onCommit?: (id: string) => void;
}

/** A new selection moves the map through the mirror. A repeated hit needs
 * its own flight, even when Enter was pressed without previewing the row. */
export function useSearchReselect(selected: string | undefined, refocus: () => void) {
  const latest = useRef<{ selected?: string; refocus: () => void } | null>(null);
  useEffect(() => {
    latest.current = { selected, refocus };
    return () => { latest.current = null; };
  }, [selected, refocus]);
  return useCallback((id: string) => {
    // The selection must match both before and after the async command.
    if (id === selected && id === latest.current?.selected) latest.current.refocus();
  }, [selected]);
}

export function SearchBox({ docked = false, store = atlasStore, storage, onCommit }: { docked?: boolean } & SearchDeps) {
  const open = useSearchOpen(store);
  const repo = useRepo(store);
  const phase = useIndex(store).phase;
  // Ranks are reach only while the measures are current: then the top files
  // are the landmarks; otherwise they are just files.
  const links = useLinks(store);
  const measured = (links.phase === "ready" || links.phase === "updating") && links.measuresCurrent;
  const mode = useMode(store);
  const theme = useTheme(store);
  const { lenses } = useLensInfos();
  const inputRef = useRef<HTMLInputElement>(null);
  // What had the focus when the field took it: the box gives it back on Esc, Enter and a command.
  const opener = useRef<HTMLElement | null>(null);
  // Shift+Enter closed the box and the set is on its way: keep the query for the pill.
  const pendingKeep = useRef(false);
  const giveFocusBack = useCallback(() => {
    const back = opener.current;
    opener.current = null;
    // Something else took the focus meanwhile (a command's own panel): leave it.
    const now = document.activeElement;
    if (now !== inputRef.current && now !== document.body) return;
    if (back?.isConnected && back !== document.body) {
      back.focus();
      if (document.activeElement === back) return;
    }
    // Start the next Tab on the map (#492). The docked rail has its own
    // webview, and the block canvas may still be loading or unavailable.
    const fallback = document.querySelector<HTMLElement>(".input-surface, [data-search-map]")
      ?? document.querySelector<HTMLElement>("[data-search-fallback]");
    if (fallback) fallback.focus();
    else inputRef.current?.blur();
  }, []);
  const listId = useId();
  // The last query outlives the box: the docked box unmounts as it closes,
  // and reopens with it selected, as the overlay box does (#521).
  const [query, setQueryState] = useState(() => lastQuery);
  const setQuery = useCallback((q: string) => {
    lastQuery = q;
    setQueryState(q);
  }, []);
  const [answer, setAnswer] = useState<Answer>(IDLE);
  const [landmarks, setLandmarks] = useState<Answer>(IDLE);
  const [expanded, setExpanded] = useState<ReadonlySet<GroupId>>(new Set());
  const [commandError, setCommandError] = useState<string | null>(null);
  const [active, setActive] = useState(-1);
  const [textFound, setTextFound] = useState<Found<TextHit>>(none);
  const [topicFound, setTopicFound] = useState<Found<TopicHit>>(none);
  const [textChips, setTextChips] = useState<ReadonlySet<TextColumn>>(new Set());
  const [topicChips, setTopicChips] = useState<ReadonlySet<Strength>>(new Set());
  const [announce, setAnnounce] = useState("");
  const topicTicket = useRef(0);
  const textTicket = useRef(0);
  // Every request gets a ticket; only the newest ticket's answer is kept.
  const ticket = useRef(0);
  const previewed = useRef<string | null>(null);

  const keyValue = storage === undefined ? pageStorage() : storage;
  const recentKey = repo ? repoKey(repo.name, repo.rootLabel) : null;
  const [recent, setRecent] = useState<string[]>([]);
  useEffect(() => {
    setRecent(recentKey ? loadRecent(keyValue, recentKey) : []);
  }, [recentKey, keyValue]);

  const kind = classify(query);

  // Names on every keystroke.
  useEffect(() => {
    if (!open) return;
    const q = classify(query);
    if (q.kind !== "names") {
      ticket.current += 1;
      setAnswer(IDLE);
      return;
    }
    const mine = ++ticket.current;
    // Keep the previous hits' query until their replacement arrives. A
    // cancelled reply can leave them on screen, but not available to export
    // as the new query's results.
    setAnswer((a) => ({ ...a, status: "loading" }));
    api.searchNames(q.text, NAME_LIMIT).then(
      (got) => {
        if (mine !== ticket.current) return;
        // Cancelled by another names request (the landmarks share the
        // lane): keep the list shown, never leave it "Searching…".
        if (got.cancelled) {
          setAnswer((a) => ({ ...a, status: "ok" }));
          return;
        }
        setAnswer({ query, status: "ok", hits: got.hits, truncated: got.truncated, total: got.total, totalCapped: got.totalCapped });
      },
      (e: unknown) => {
        if (mine !== ticket.current) return;
        if (failureStatus(e) === "failed") console.error("atlas: search failed", e);
        setAnswer({ ...IDLE, query, status: failureStatus(e) });
      },
    );
  }, [query, open]);

  // Text hits for `text:`, after the back end's pause.
  useEffect(() => {
    const q = classify(query);
    const mine = ++textTicket.current;
    if (!open || q.kind !== "text" || q.text === "") {
      setTextFound(none);
      return;
    }
    setTextFound((f) => ({ ...f, query, status: "loading" }));
    api.searchText(q.text, TEXT_LIMIT).then(
      (got) => {
        if (mine !== textTicket.current) return;
        if (got.cancelled) return;
        setTextFound({
          ...none<TextHit>(),
          query,
          status: "ok",
          hits: got.hits,
          truncated: got.truncated,
          total: got.total,
          totalCapped: got.totalCapped,
          notes: got.notes,
        });
      },
      (e: unknown) => {
        if (mine !== textTicket.current) return;
        if (failureStatus(e) === "failed") console.error("atlas: text search failed", e);
        setTextFound({ ...none<TextHit>(), query, status: failureStatus(e) });
      },
    );
  }, [query, open]);

  // Topic matches for a plain word, under the names.
  useEffect(() => {
    const q = classify(query);
    const mine = ++topicTicket.current;
    if (!open || q.kind !== "names" || !isTopicQuery(q.text)) {
      setTopicFound(none);
      return;
    }
    setTopicFound((f) => ({ ...f, query, status: "loading" }));
    api.searchTopic(q.text, TOPIC_LIMIT).then(
      (got) => {
        if (mine !== topicTicket.current) return;
        if (got.cancelled) return;
        setTopicFound({
          query,
          status: "ok",
          hits: got.hits,
          truncated: got.truncated,
          total: got.total,
          totalCapped: got.totalCapped,
          counts: got.counts,
          notes: got.notes,
          topic: got.topic ?? null,
        });
      },
      (e: unknown) => {
        if (mine !== topicTicket.current) return;
        // A topic answer is a bonus under the names: a failure shows nothing.
        if (failureStatus(e) === "failed") console.error("atlas: topic search failed", e);
        setTopicFound({ ...none<TopicHit>(), query, status: failureStatus(e) });
      },
    );
  }, [query, open]);

  // The landmarks for the empty box: the highest-ranked names (an empty
  // query, atlas-graph search). Fetched when the box opens and when the
  // index moves on, and only while the box is empty: they share the back
  // end's names lane with the typed query, where a newer request cancels an
  // older one.
  const isEmpty = kind.kind === "empty";
  useEffect(() => {
    if (!open || repo == null || !isEmpty) {
      if (!open || repo == null) setLandmarks(IDLE);
      return;
    }
    let live = true;
    api.searchNames("", NAME_LIMIT).then(
      (got) => {
        if (live && !got.cancelled) setLandmarks({ ...IDLE, status: "ok", hits: got.hits, total: got.hits.length });
      },
      (e: unknown) => {
        if (live) setLandmarks({ ...IDLE, status: failureStatus(e) });
      },
    );
    return () => {
      live = false;
    };
  }, [open, repo, phase, isEmpty]);

  const ctx: CommandContext = useMemo(
    () => ({
      mode,
      theme,
      lenses,
      setMode: (m) => api.setMode(m),
      setTheme: (t) => api.setTheme(t),
      setLens: (l) => api.setLens(l),
      loadCustomLens: (path) => api.loadCustomLens(path),
      fitAll: () => api.fitAll(),
      openTool: (tool) => {
        if (store.getState().local.openTool !== tool) toggleTool(tool, store);
      },
      query,
      setQuery,
      scip: links.scip ?? null,
      useScipIndex: (path) => api.useScipIndex(path),
    }),
    [mode, theme, lenses, store, query, links.scip],
  );
  const commands: Command[] = useMemo(
    () => (kind.kind === "names" ? matchCommands(kind.text, allCommands(ctx)) : []),
    [kind.kind, kind.kind === "names" ? kind.text : "", ctx],
  );

  const empty = kind.kind === "empty";
  const shown = empty ? landmarks : answer;
  const textShown = useMemo(() => filterText(textFound.hits, textChips), [textFound.hits, textChips]);
  const topicShown = useMemo(() => filterTopic(topicFound.hits, topicChips), [topicFound.hits, topicChips]);
  const groups = useMemo(() => {
    if (kind.kind === "text") return buildTextGroups(textShown, textFound.truncated, expanded);
    if (kind.kind !== "names" && !empty) return [];
    return buildGroups({
      hits: shown.hits,
      truncated: shown.truncated,
      commands,
      recent,
      empty,
      expanded,
      topic: topicShown,
      topicTruncated: topicFound.truncated,
    });
  }, [kind.kind, empty, shown, commands, recent, expanded, textShown, textFound.truncated, topicShown, topicFound.truncated]);
  const rows = useMemo(() => flatRows(groups), [groups]);

  // The list changed under the active row: keep it in range.
  useEffect(() => {
    setActive((a) => (a >= rows.length ? rows.length - 1 : a));
  }, [rows.length]);

  // Previews go out at most once a frame, the newest replacing any not yet
  // sent, so holding an arrow key never queues flights.
  const pendingPreview = useRef<string | null>(null);
  const frame = useRef<number | null>(null);
  // A preview was sent since the box opened: ending it has work to do.
  const previewing = useRef(false);
  const preview = useCallback((id: string) => {
    pendingPreview.current = id;
    frame.current ??= requestAnimationFrame(() => {
      frame.current = null;
      const next = pendingPreview.current;
      pendingPreview.current = null;
      if (next == null || previewed.current === next) return;
      previewed.current = next;
      previewing.current = true;
      void api.previewNode(next, false).catch((e: unknown) => {
        if (failureStatus(e) === "failed") console.error("atlas: could not preview", e);
      });
    });
  }, []);

  /**
   * Ends the preview: the hover goes; with `restore` (Esc) the camera flies
   * back to where it was when the box opened. Resolves once Rust has it.
   */
  const endPreview = useCallback((restore: boolean): Promise<void> => {
    if (frame.current != null) cancelAnimationFrame(frame.current);
    frame.current = null;
    pendingPreview.current = null;
    previewed.current = null;
    if (!previewing.current) return Promise.resolve();
    previewing.current = false;
    return api.previewNode(null, restore).catch((e: unknown) => {
      if (failureStatus(e) === "failed") console.error("atlas: could not end the preview", e);
    });
  }, []);

  // A new query starts at the top with every group folded, and the row
  // that was lit is no longer in the list: its preview ends.
  useEffect(() => {
    setExpanded(new Set());
    setActive(-1);
    setAnnounce("");
    void endPreview(false);
  }, [query, endPreview]);

  // However the box closed (the docked rail's button, the repository
  // going away) or unmounted, the preview ends with it.
  useEffect(() => {
    if (!open) void endPreview(false);
  }, [open, endPreview]);
  useEffect(() => () => void endPreview(false), [endPreview]);

  // The collapsed pill shows the last query only while the results it kept
  // are lit on the map; otherwise it shows the placeholder (#492).
  const lit = useHighlight(store);
  useEffect(() => {
    if (open || query === "") return;
    if (pendingKeep.current) {
      if (searchOwns(lit)) pendingKeep.current = false;
      return;
    }
    if (!searchOwns(lit)) setQuery("");
  }, [open, lit, query]);

  const close = useCallback(
    (restore: boolean): Promise<void> => {
      setSearchOpen(false, store);
      return endPreview(restore);
    },
    [endPreview, store],
  );

  // Opened by the shortcut or the docked rail's button: the field takes the
  // focus with its text selected, so typing replaces the last query.
  useEffect(() => {
    if (!open || document.activeElement === inputRef.current) return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [open]);

  const choose = useCallback(
    (row: Row | undefined) => {
      if (!row) return;
      switch (row.type) {
        case "more":
          setExpanded((s) => new Set([...s, row.group]));
          return;
        case "recent":
          setQuery(row.query);
          inputRef.current?.focus();
          return;
        case "command":
          if (row.command.inline) {
            // The box stays open until the command works, so its message
            // (a line of a bad file) is read where it was asked for.
            setCommandError(null);
            void Promise.resolve()
              .then(() => row.command.run(ctx))
              .then(() => {
                inputRef.current?.blur();
                return close(false);
              })
              .catch((e: unknown) => {
                setCommandError(commandMessage(e));
              });
            return;
          }
          if (row.command.keepOpen) {
            void Promise.resolve(row.command.run(ctx)).catch((e: unknown) => {
              console.error("atlas: a search command failed", e);
            });
            inputRef.current?.focus();
            return;
          }
          void close(false)
            .then(() => row.command.run(ctx))
            .catch((e: unknown) => {
              console.error("atlas: a search command failed", e);
            })
            .finally(giveFocusBack);
          return;
        case "node":
        case "text":
        case "topic": {
          const id = row.type === "node" ? row.hit.id : rowTarget(row)!;
          // A text hit opens its code at the first matching line (#528): one
          // session command, so the docked inspector's webview gets it too.
          const at = row.type === "text" ? row.hit.lines[0] : undefined;
          const code = row.type === "text" && at ? { file: row.hit.file, line: at.line } : null;
          if (recentKey && !empty) setRecent(rememberRecent(keyValue, recentKey, query));
          // End the preview before selecting and flying once in native history.
          void close(false)
            .then(() => api.select(id))
            .then(() => onCommit?.(id))
            .then(() =>
              // A line past the end (the file changed since the search) leaves the selection and the flight alone.
              code
                ? api.showCode(code.file, code.line).catch((e: unknown) => {
                    console.error("atlas: could not show the code at the hit", e);
                  })
                : undefined,
            )
            .then(() => api.flyTo({ node: id }))
            .catch((e: unknown) => {
              console.error("atlas: could not fly to the search result", e);
            })
            .finally(giveFocusBack);
          return;
        }
      }
    },
    [close, ctx, recentKey, empty, keyValue, query, giveFocusBack, onCommit],
  );

  const fresh = (found: { query: string; status: Status }) => found.query === query && found.status === "ok";
  // Include folded rows but never commands, history, source snippets or query text.
  const exports: ExportChoice[] = [];
  if (kind.kind === "names" && fresh(answer) && answer.hits.length) {
    exports.push({
      id: "names", label: exporting.names, limited: answer.truncated,
      table: () => ({
        name: "search-names",
        columns: ["kind", "match", "field", "path"],
        rows: answer.hits.map((h) => [h.kind, h.text, h.field, h.path ?? ""]),
      }),
    });
  }
  if (kind.kind === "names" && fresh(topicFound) && topicShown.length) {
    exports.push({
      id: "topic", label: exporting.topic, limited: topicFound.truncated,
      table: () => ({
        name: "search-topic",
        columns: ["strength", "path", "firstReason", "line", "places"],
        rows: topicShown.map((h) => {
          const reason = h.reasons[0];
          return [h.strength, h.path, reason?.text ?? "", reason?.line?.line ?? "", reason?.count ?? ""];
        }),
      }),
    });
  }
  if (kind.kind === "text" && fresh(textFound) && textShown.length) {
    exports.push({
      id: "text", label: exporting.text, limited: textFound.truncated,
      table: () => ({
        name: "search-text",
        columns: ["kind", "name", "path", "columns", "listedLines", "matchingLines"],
        rows: textShown.map((h) =>
          [h.kind, h.name, h.path, h.columns.join(", "), h.lines.map((l) => l.line).join(", "), h.matchingLines]),
      }),
    });
  }

  /** What Shift+Enter keeps: what the list shows, by the query's kind. */
  const keepable = (): { label: string; light: Light } | null => {
    // Only answers to the query as it stands: a slower, older one is not kept under its label.
    if (kind.kind === "text") {
      if (!fresh(textFound)) return null;
      const light = textLight(textShown);
      return light.nodes.length > 0 ? { label: keptLabel("text", kind.text), light } : null;
    }
    if (kind.kind !== "names") return null;
    // The topic matches when the word has any; otherwise the names listed.
    const topic = topicLight(fresh(topicFound) ? topicShown : []);
    if (topic.nodes.length > 0) return { label: keptLabel("topic", kind.text), light: topic };
    const names = nameLight(fresh(shown) ? shown.hits : []);
    return names.nodes.length > 0 ? { label: keptLabel("names", kind.text), light: names } : null;
  };

  const keep = () => {
    const k = keepable();
    if (!k) {
      setAnnounce(results.keptNothing);
      return;
    }
    if (recentKey) setRecent(rememberRecent(keyValue, recentKey, query));
    pendingKeep.current = true;
    inputRef.current?.blur();
    // The box closes where it is: the camera stays, the set stays lit.
    const previous = getKeptLabel();
    const previousSet = keptSet();
    // The label is the search's before the set arrives, so the kept line
    // (KeptLine) knows the set as the search's the moment it shows (#521).
    void close(false)
      .then(() => {
        setKeptLabel(k.label);
        // The search's kept set (#609): put back when a writer releases its own.
        noteLit(k.label, k.light);
        announceKept = true;
        return api.setHighlight(k.label, k.light.nodes, k.light.tiers);
      })
      .catch((e: unknown) => {
        // The set lit before stays lit, and stays the search's if it was.
        setKeptLabel(previous);
        // The lit set's owner is whoever lit what is still on the map.
        noteLit(store.getState().mirror?.highlight?.label ?? null);
        restoreKept(previousSet);
        announceKept = false;
        pendingKeep.current = false;
        // Nothing this query kept is lit: the pill shows the placeholder (#492).
        setQuery("");
        console.error("atlas: could not keep the results lit", e);
      });
  };

  const moveTo = (next: number) => {
    setActive(next);
    const hit = rowNode(rows[next]);
    // A row with no node (a command, Show all) leaves the last preview lit.
    const target = hit?.id ?? rowTarget(rows[next]);
    if (target) preview(target);
    document.getElementById(`${listId}-row-${next}`)?.scrollIntoView?.({ block: "nearest" });
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const moves: Record<string, Move> = { ArrowDown: "next", ArrowUp: "prev", PageDown: "pageDown", PageUp: "pageUp" };
    if (e.key in moves) {
      e.preventDefault();
      if (!open) setSearchOpen(true, store);
      moveTo(moveActive(active, rows.length, moves[e.key]));
      return;
    }
    if ((e.key === "Home" || e.key === "End") && e.ctrlKey) {
      e.preventDefault();
      moveTo(moveActive(active, rows.length, e.key === "Home" ? "first" : "last"));
      return;
    }
    if (e.key === "Enter" && e.shiftKey) {
      e.preventDefault();
      keep();
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      // Enter with nothing chosen takes the first row.
      choose(rows[active >= 0 ? active : 0]);
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      // Esc cancels: the camera goes back to where the box opened.
      void close(true);
      giveFocusBack();
    }
  };

  // Focus leaving the whole box (not a click on a row) closes the list.
  const rootRef = useRef<HTMLDivElement>(null);
  const tabbedOut = useRef("");
  const onBlur = (e: React.FocusEvent) => {
    if (rootRef.current?.contains(e.relatedTarget as Node | null)) return;
    // Docked, the box is the rail column's panel and closing unmounts it:
    // focus leaving the webview (Tab past the last control, a click on the
    // map) keeps it, as a tool's panel stays, so Shift+Tab comes back to it
    // with its results (#521). Another control of the rail closes it.
    if (docked && e.relatedTarget == null) return;
    // Tab out of the open box: Shift+Tab back brings the query and its
    // results back (#521), though the closed pill shows the placeholder (#492).
    // Esc, Enter and a command close the box first, so they leave nothing.
    tabbedOut.current = store.getState().local.searchOpen ? query : "";
    // A click elsewhere keeps the view: the user is already looking there.
    void close(false);
  };

  // One number everywhere (#521): the matches the back end found, not the rows listed.
  const count: Count =
    kind.kind === "text"
      ? textCount(textFound, textShown.length, textChips.size > 0)
      : kind.kind === "names"
        ? addCounts(answerCount(shown), topicCount(topicFound, topicChips, topicShown.length), { n: commands.length, capped: false })
        : NO_COUNT;
  const textNotes = kind.kind === "text" && textFound.status === "ok" && textFound.notes.length > 0;
  const status = statusLine(
    kind,
    kind.kind === "text" ? textFound.status : shown.status,
    count,
    rows.length,
    repo != null,
    // A note explains an empty list only when the back end sent nothing; chips that hide every hit do not.
    textNotes && textFound.hits.length === 0,
  );
  const topicNotes = kind.kind === "names" && topicFound.status === "ok" ? topicFound.notes : [];
  const firstTopicGroup = groups.find((x) => x.id.startsWith("topic-"))?.id;
  const activeId = active >= 0 && active < rows.length ? `${listId}-row-${active}` : undefined;
  let index = 0;

  return (
    <div
      ref={rootRef}
      className={`search${open ? " is-open" : ""}${docked ? " is-docked" : ""}`}
      onBlur={onBlur}
      data-testid="search"
    >
      <div className="search-field">
        <SearchIcon />
        <input
          ref={inputRef}
          type="text"
          role="combobox"
          className="search-input"
          aria-label={text.inputLabel}
          aria-expanded={open}
          aria-controls={listId}
          aria-autocomplete="list"
          aria-keyshortcuts="Control+K Meta+K"
          aria-activedescendant={open ? activeId : undefined}
          placeholder={text.placeholder}
          spellCheck={false}
          autoComplete="off"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setCommandError(null);
            if (!open) setSearchOpen(true, store);
          }}
          onFocus={(e) => {
            const from = e.relatedTarget;
            // Only a fresh opening names the opener: a refocus while open (alt-tab) keeps it.
            if (!open) opener.current = from instanceof HTMLElement ? from : null;
            // Back from the next control with Shift+Tab: the query left by Tab comes back.
            const back = tabbedOut.current;
            tabbedOut.current = "";
            // The effect that clears the closed pill may have queued a state
            // update without committing it yet. Always queue the restore after
            // that clear, even if this render still sees the old query (#622).
            if (!open && back !== "" && from instanceof HTMLElement && !rootRef.current?.contains(from)) setQuery(back);
            setSearchOpen(true, store);
          }}
          onKeyDown={onKeyDown}
        />
        {!open && (
          <kbd className="search-shortcut" aria-hidden="true">
            {isMac() ? text.shortcutMac : text.shortcutOther}
          </kbd>
        )}
      </div>
      {open && (
        <div className="search-popup">
          {empty && recent.length === 0 && <p className="search-note quiet">{`${text.examples} ${results.examples}`}</p>}
          {commandError != null && (
            <p className="search-note" role="alert">
              {commandError}
            </p>
          )}
          {kind.kind === "later" && <p className="search-note">{text.later(kind.prefix)}</p>}
          {kind.kind === "text" && kind.text === "" && <p className="search-note">{results.textEmpty}</p>}
          {kind.kind === "text" && kind.text !== "" && (
            <>
              <TextChips
                shown={textChips}
                onToggle={(c) => setTextChips((s) => toggled(s, c))}
              />
              {(textFound.status === "notReady" || (textNotes && textFound.hits.length === 0)) && (
                <p className="search-note">{results.textNotReady}</p>
              )}
              {/* "Nothing matches." and "Searching…" are the status line's, once (#521). */}
              {textNotes && <Notes notes={textFound.notes} />}
            </>
          )}
          {kind.kind === "names" && topicFound.hits.length > 0 && (
            <TopicChips shown={topicChips} onToggle={(s) => setTopicChips((c) => toggled(c, s))} />
          )}
          {kind.kind === "names" && topicFound.hits.length > 0 && topicChips.size > 0 && topicShown.length === 0 && (
            <p className="search-note" data-testid="search-chip-empty">
              {chipEmptyLine(topicChips, topicFound.counts)}
            </p>
          )}
          <ExportChoices key={query} choices={exports} filter={[...textChips, ...topicChips].join(",")} />
          <div id={listId} role="listbox" aria-label={text.listLabel} className="search-list">
            {groups.map((g) => (
              <div key={g.id} role="group" aria-labelledby={`${listId}-${g.id}`} className="search-group">
                <div id={`${listId}-${g.id}`} className="search-group-title" role="presentation">
                  {g.id === "landmarks" && !measured ? text.group.files : groupTitle(g.id)}
                </div>
                {g.id === firstTopicGroup && (
                  <div className="search-group-note quiet" role="presentation">
                    {topicFound.topic != null
                      ? results.topicTitle(topicFound.topic)
                      : results.notATopic(answeredWord(topicFound.query))}
                  </div>
                )}
                {g.id.startsWith("topic-") && g.id === groups.find((x) => x.id.startsWith("topic-"))?.id && (
                  <div className="search-group-note quiet" role="presentation">
                    {results.topicNote}
                  </div>
                )}
                {g.id === "landmarks" && measured && <div className="search-group-note quiet" role="presentation">{text.landmarksNote}</div>}
                {g.rows.map((row) => {
                  const i = index++;
                  return (
                    <div
                      key={row.key}
                      id={`${listId}-row-${i}`}
                      role="option"
                      aria-label={rowLabel(row)}
                      aria-selected={i === active}
                      className={`search-row search-row-${row.type}${i === active ? " is-active" : ""}`}
                      // Keep the focus in the field: a click on a row is a choice, not a blur.
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => choose(row)}
                    >
                      <RowBody row={row} />
                    </div>
                  );
                })}
                {g.more && <div className="search-group-note quiet" role="presentation">{text.moreThanSent}</div>}
              </div>
            ))}
          </div>
          {empty && recent.length > 0 && (
            <button
              type="button"
              className="search-clear"
              // Keep the focus in the field.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => {
                if (recentKey) clearRecent(keyValue, recentKey);
                setRecent([]);
                inputRef.current?.focus();
              }}
            >
              {text.clearRecent}
            </button>
          )}
          {kind.kind === "names" && isTopicQuery(kind.text) && topicFound.status === "loading" && topicShown.length === 0 && (
            <p className="search-note quiet">{results.topicSearching}</p>
          )}
          {topicNotes.length > 0 && <Notes notes={topicNotes} />}
          {kind.kind !== "empty" && keepable() != null && (
            <p className="search-note quiet">{results.keepHint}</p>
          )}
          <p className="search-status quiet" aria-live="polite">
            {status}
          </p>
          <p className="search-sr" aria-live="polite" role="status">
            {announce}
          </p>
        </div>
      )}
      {/* Docked, the rail shows the kept line: this box unmounts as it closes. */}
      {!docked && <KeptLine store={store} />}
    </div>
  );
}

function statusLine(
  kind: ReturnType<typeof classify>,
  status: Status,
  count: Count,
  rows: number,
  hasRepo: boolean,
  explained: boolean,
): string {
  if (kind.kind === "later" || (kind.kind === "text" && (kind.text === "" || status === "notReady"))) return "";
  // No count from the back end (the empty box, a failed answer): the rows listed.
  const matches = count.n > 0 ? results.matches(count.n, count.capped) : results.matches(rows, false);
  if (!hasRepo || status === "noRepository") return rows > 0 ? matches : text.noRepository;
  if (status === "notReady") return rows > 0 ? matches : text.notReady;
  if (status === "failed") return text.failed;
  if (status === "loading" && rows === 0) return text.searching;
  if (kind.kind === "empty") return "";
  // A note above already says why nothing is listed (no text index).
  if (rows === 0 && status === "ok") return explained ? "" : text.noMatches;
  return matches;
}

/** The word a topic answer is for (its query, which is a plain word). */
function answeredWord(query: string): string {
  const q = classify(query);
  return q.kind === "names" ? q.text.trim() : query.trim();
}

/** Pressed strength chips that list nothing (#521): none found, or none of them sent. */
function chipEmptyLine(chips: ReadonlySet<Strength>, counts: StrengthCounts): string {
  const pressed = STRENGTHS.filter((s) => chips.has(s));
  const kinds = pressed.map((s) => results.chip[s]).join(" or ");
  const found = pressed.reduce((n, s) => n + counts[s], 0);
  return found > 0 ? results.chipCut(kinds, found) : results.chipEmpty(kinds);
}

/** Why some evidence was not searched, from the back end, as given. */
function Notes({ notes }: { notes: readonly string[] }): ReactNode {
  return (
    <div className="search-notes quiet">
      <p className="search-note">{results.notesLabel}</p>
      <ul>
        {notes.map((n, i) => (
          <li key={i}>{n}</li>
        ))}
      </ul>
    </div>
  );
}

/** A row's name for screen readers (#521): its parts with separators, a text hit's first line too. */
export function rowLabel(row: Row): string {
  switch (row.type) {
    case "node": {
      const h = row.hit;
      const path = h.path != null && h.field !== "path" ? h.path : null;
      return results.rowLabel([h.text, h.kind === "file" ? text.kindFile : text.kindSymbol, path]);
    }
    case "text": {
      const h = row.hit;
      const first = h.lines[0];
      return results.rowLabel([
        h.name,
        h.kind === "file" ? text.kindFile : text.kindSymbol,
        h.path,
        first ? results.lineLabel(first.line, first.text) : null,
      ]);
    }
    case "topic": {
      const r = row.hit.reasons[0];
      return results.rowLabel([
        row.hit.path,
        text.kindFile,
        r?.text,
        r && r.count > 1 ? results.placesLabel(r.count) : null,
        r?.line ? results.lineLabel(r.line.line, r.line.text) : null,
      ]);
    }
    case "recent":
      return results.rowLabel([text.recentRow, row.query]);
    case "command":
      return row.command.name;
    case "more":
      return text.showAll(row.hidden);
  }
}

function RowBody({ row }: { row: Row }): ReactNode {
  switch (row.type) {
    case "node": {
      const h = row.hit;
      const isFile = h.kind === "file";
      return (
        <>
          <span className="search-kind quiet">{isFile ? text.kindFile : text.kindSymbol}</span>
          <span className="search-name">
            <Marked value={h.text} matched={h.matched} />
          </span>
          {h.path != null && h.field !== "path" && <span className="search-path quiet">{h.path}</span>}
        </>
      );
    }
    case "text":
      return <TextRow hit={row.hit} />;
    case "topic":
      return <TopicRow hit={row.hit} />;
    case "recent":
      return (
        <>
          <span className="search-kind quiet">{text.recentRow}</span>
          <span className="search-name">{row.query}</span>
        </>
      );
    case "command":
      return <span className="search-name">{row.command.name}</span>;
    case "more":
      return <span className="search-name quiet">{text.showAll(row.hidden)}</span>;
  }
}

function SearchIcon() {
  return (
    <svg className="search-icon" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
      <circle cx="7" cy="7" r="5" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M11 11l3.5 3.5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}

function groupTitle(id: GroupId): string {
  switch (id) {
    case "text":
      return results.group.text;
    case "topic-strong":
      return results.group.strong;
    case "topic-likely":
      return results.group.likely;
    case "topic-mentioned":
      return results.group.mentioned;
    default:
      return text.group[id];
  }
}

function toggled<T>(set: ReadonlySet<T>, v: T): ReadonlySet<T> {
  const next = new Set(set);
  if (!next.delete(v)) next.add(v);
  return next;
}
