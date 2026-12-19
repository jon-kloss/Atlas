// The first-launch screen (#137, SDD 17.3, 21): a drop target that says what
// to do, with the recent repositories below it. Shown when no repository is
// open, and in a compact form over a repository with no files.
//
// The drop itself is native: Tauri hands the dropped path to Rust, which
// opens the folder. The page hears only whether a drag is over the window
// (`drop.hover`) and why a drop was refused; no path comes to the page and
// none goes back (recent entries are opened by id).

import { EditorPicker } from "../../editor/EditorPicker.tsx";
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiFailure, api } from "../../api/client.ts";
import type { RecentEntry } from "../../api/client.ts";
import { useDrop, useIndex, useRepo } from "../../state/selectors.ts";
import { firstStrings as t } from "../../strings.ts";
import { NOTICE_MS, firstMode, nextRow, noticeText } from "./first.ts";
import "./first.css";

export function FirstLaunch() {
  const mode = firstMode(useRepo(), useIndex());
  return mode == null ? null : <Panel mode={mode} />;
}

function Panel({ mode }: { mode: "full" | "compact" }) {
  const drop = useDrop();
  const [recent, setRecent] = useState<RecentEntry[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const opens = useRef<(HTMLButtonElement | null)[]>([]);
  const forgets = useRef<(HTMLButtonElement | null)[]>([]);

  const reload = useCallback(async () => {
    try {
      setRecent(await api.listRecent());
    } catch (e: unknown) {
      console.error("atlas: could not list the recent repositories", e);
      setRecent([]);
    }
  }, []);
  useEffect(() => {
    void reload();
  }, [reload]);

  // A refused drop shows its words for a while. A notice already there when
  // the panel appeared is old news.
  const seen = useRef(drop.noticeCount);
  const [noticeShown, setNoticeShown] = useState(false);
  useEffect(() => {
    if (drop.noticeCount === seen.current) return;
    seen.current = drop.noticeCount;
    setNoticeShown(true);
    const timer = window.setTimeout(() => setNoticeShown(false), NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [drop.noticeCount]);

  // Keyboard-only start (SDD 17.4): the first recent repository you can open
  // takes the focus when the list arrives, unless something has it already.
  const focused = useRef(false);
  useEffect(() => {
    if (focused.current || recent == null || mode !== "full") return;
    const first = recent.findIndex((r) => r.exists);
    if (first >= 0 && (document.activeElement == null || document.activeElement === document.body)) {
      opens.current[first]?.focus();
    }
    focused.current = true;
  }, [recent, mode]);

  const open = async (entry: RecentEntry) => {
    if (!entry.exists) return;
    setFailure(null);
    try {
      await api.openRecent(entry.id);
    } catch (e: unknown) {
      // `refused` also means "an open is already under way": only a folder
      // the fresh list shows as missing is reported as gone.
      let gone = false;
      if (e instanceof ApiFailure && e.error.code === "refused") {
        const fresh = await api.listRecent().catch(() => null);
        gone = fresh?.find((r) => r.id === entry.id)?.exists === false;
      }
      setFailure(gone ? t.gone : t.openFailed);
      await reload();
    }
  };

  const forget = async (entry: RecentEntry, index: number) => {
    setFailure(null);
    try {
      await api.forgetRecent(entry.id);
    } catch (e: unknown) {
      // Already gone from the list: the reload below shows it.
      console.error("atlas: could not forget a recent repository", e);
    }
    await reload();
    // Keep the focus in the list: the row that took this one's place.
    const rows = Math.max(0, (recent?.length ?? 1) - 1);
    const next = Math.min(index, rows - 1);
    window.setTimeout(() => (forgets.current[next] ?? opens.current[next])?.focus(), 0);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLUListElement>) => {
    const rows = recent?.length ?? 0;
    const active = document.activeElement;
    const column = forgets.current.includes(active as HTMLButtonElement) ? forgets : opens;
    const at = column.current.indexOf(active as HTMLButtonElement);
    if (at < 0 || !["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    column.current[nextRow(at, rows, event.key)]?.focus();
  };

  const rows = recent ?? [];
  return (
    <section
      className={`first-panel${mode === "compact" ? " is-compact" : ""}${drop.hover ? " is-dropping" : ""}`}
      data-panel
      data-testid="first-launch"
      aria-label={t.panelLabel}
    >
      {mode === "compact" && <p className="first-empty">{t.emptyRepo}</p>}
      <div
        className={`first-drop${drop.hover ? " is-hover" : ""}`}
        data-testid="drop-target"
        data-hover={drop.hover ? "true" : "false"}
        role="group"
        aria-label={t.dropTarget}
      >
        <p className="first-drop-text">
          {t.dropBefore}
          <code>{t.dropCommand}</code>
          {t.dropAfter}
        </p>
      </div>
      <div className="first-messages" role="status">
        {noticeShown && drop.notice != null && (
          <p className="first-notice" data-testid="drop-notice">
            {noticeText(drop.notice)}
          </p>
        )}
        {failure != null && (
          <p className="first-notice" data-testid="open-failure">
            {failure}
          </p>
        )}
      </div>
      {rows.length > 0 && (
        <>
          <h2 className="first-recent-title">{t.recentTitle}</h2>
          <ul className="first-recent" aria-label={t.recentListLabel} onKeyDown={onKeyDown}>
            {rows.map((entry, i) => (
              <li key={entry.id} className="first-row" data-exists={entry.exists ? "true" : "false"}>
                <button
                  type="button"
                  className="first-open"
                  // Disabled in look and in meaning, but still reachable by
                  // keyboard so a screen reader can say why.
                  aria-disabled={!entry.exists}
                  aria-label={t.open(entry.name)}
                  aria-describedby={entry.exists ? undefined : `first-missing-${entry.id}`}
                  ref={(el) => {
                    opens.current[i] = el;
                  }}
                  onClick={() => void open(entry)}
                >
                  <span className="first-name">{entry.name}</span>
                  <span className="first-path">{entry.displayPath}</span>
                  {!entry.exists && (
                    <span className="first-missing" id={`first-missing-${entry.id}`}>
                      {t.missing}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  className="first-forget"
                  aria-label={t.forgetLabel(entry.name)}
                  ref={(el) => {
                    forgets.current[i] = el;
                  }}
                  onClick={() => void forget(entry, i)}
                >
                  {t.forget}
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
      {recent != null && rows.length === 0 && mode === "full" && (
        <p className="first-none">{t.recentNone}</p>
      )}
      <EditorPicker />
    </section>
  );
}
