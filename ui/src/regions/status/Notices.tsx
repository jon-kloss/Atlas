// Notices above the status area (#136): not a git repository, low-power
// mode, and the index error with its log path and Rebuild index. They sit
// beside the map's bottom edge, take pointer events only on themselves, and
// leave the map where it is (SDD 17.3: "The last good index stays on
// screen").

import { useEffect, useState, useSyncExternalStore } from "react";
import { api, ApiFailure } from "../../api/client.ts";
import type { History, IndexError } from "../../api/client.ts";
import { editorNotice } from "../../editor/openInEditor.ts";
import { statusStrings as t, editorStrings } from "../../strings.ts";
import { historyDate, type NoticeId } from "./status.ts";

interface Props {
  ids: NoticeId[];
  error: IndexError | null;
  history?: History;
  onDismiss: () => void;
}

export function Notices({ ids, error, history, onDismiss }: Props) {
  const [dismissed, setDismissed] = useState<ReadonlySet<NoticeId>>(new Set());
  const shown = ids.filter((id) => id === "index-error" || !dismissed.has(id));
  const editorMessage = useSyncExternalStore(editorNotice.subscribe, editorNotice.get);
  if (shown.length === 0 && editorMessage == null) return null;
  const dismiss = (id: NoticeId | "editor") => {
    if (id === "editor") editorNotice.set(null);
    else setDismissed(new Set([...dismissed, id]));
    onDismiss();
  };

  return (
    <div className="status-notices" role="region" aria-label={t.noticesLabel}>
      {editorMessage != null && (
        <div
          className="status-notice is-error"
          data-panel
          data-notice="editor"
          role="status"
          aria-label={editorStrings.noticeLabel}
        >
          <p>{editorMessage}</p>
          <button type="button" className="status-button" onClick={() => dismiss("editor")}>
            {t.dismiss}
          </button>
        </div>
      )}
      {shown.map((id) =>
        id === "index-error" ? (
          <ErrorNotice key={id} error={error} />
        ) : (
          <div key={id} className="status-notice" data-panel data-notice={id} role="status">
            <p>{noticeText(id, history)}</p>
            <button type="button" className="status-button" onClick={() => dismiss(id)}>
              {t.dismiss}
            </button>
          </div>
        ),
      )}
    </div>
  );
}

function noticeText(id: NoticeId, history: History | undefined): string {
  switch (id) {
    case "not-git":
      return t.notGit;
    case "short-history":
      return history?.oldestTime != null
        ? t.shortHistory(historyDate(history.oldestTime))
        : t.shortHistoryUnknown;
    default:
      return t.lowPower;
  }
}

function ErrorNotice({ error }: { error: IndexError | null }) {
  const [mapStatus, setMapStatus] = useState("");
  // Progress can be nonzero before a first failure. The overview reads
  // the actual retained graph, even if this webview missed Ready.
  useEffect(() => {
    let current = true;
    setMapStatus("");
    void api.getRepoOverview().then(
      (overview) => {
        if (current && overview.kind === "repo") setMapStatus(t.lastGoodMap);
      },
      (e: unknown) => {
        if (current && e instanceof ApiFailure && e.error.code === "notFound") setMapStatus(t.noIndex);
      },
    );
    return () => { current = false; };
  }, [error]);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const rebuild = () => {
    setBusy(true);
    setFailed(false);
    api
      .rebuildIndex()
      .catch((e: unknown) => {
        console.error("atlas: could not start a rebuild", e);
        setFailed(true);
      })
      .finally(() => setBusy(false));
  };
  return (
    <div
      id="index-error-notice"
      className="status-notice is-error"
      data-panel
      data-notice="index-error"
      role="alert"
      tabIndex={-1}
    >
      <p className="status-notice-title">{t.indexErrorTitle}</p>
      {/* Index text: the message and the path are shown as text, selectable. */}
      {error != null && <p className="status-selectable">{error.message}</p>}
      {error?.logPath != null && (
        <p>
          <span className="status-quiet">{t.logPath}: </span>
          <span className="status-selectable status-mono">{error.logPath}</span>
        </p>
      )}
      {mapStatus && <p className="status-quiet">{mapStatus}</p>}
      {failed && <p>{t.rebuildFailed}</p>}
      <button type="button" className="status-button" disabled={busy} onClick={rebuild}>
        {busy ? t.rebuilding : t.rebuild}
      </button>
    </div>
  );
}
