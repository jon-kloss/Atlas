// The inspector's Code tab (#143, #144, SDD 13.1): the selected file's source
// in CodeMirror 6 with the open files as tabs, editable unless Rust marked
// the file read-only. One `EditorView` is drawn for the tab's life; the
// files' states live in the session, so a tab switch keeps scroll,
// selection, edits and undo history. Ctrl+S or Cmd+S saves while focus is
// anywhere in the panel and never reaches the system or the map.

import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent } from "react";
import { EditorState, type ChangeSet } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { api, type NodeRef } from "../api/client.ts";
import { registerCursorProvider } from "../editor/openInEditor.ts";
import { setLayout } from "../state/store.ts";
import { useLayoutState } from "../state/selectors.ts";
import { DEFAULT_WIDTH, maxWidth } from "../regions/inspectorSize.ts";
import { codeStrings as t } from "../strings.ts";
import { BinaryInfo } from "./BinaryInfo.tsx";
import { CompareView } from "./CompareView.tsx";
import { editorExtensions } from "./editorSetup.ts";
import { codeSession as session, type ActiveFile, type CodeSession, type FileNote } from "./session.ts";
import { TabStrip } from "./TabStrip.tsx";
import "./code.css";

/** The width before "widen", kept for the page's life so "narrow" goes back to it. */
let widenedFrom: number | null = null;

/** A file or a symbol to show; a symbol opens its file at its first line. */
export type CodeTarget = Pick<NodeRef, "id" | "kind" | "name" | "path"> & {
  /** A file opens at this line (1-based), e.g. a connection's first site (#448). */
  line?: number;
  /** A session code request's `seq` (#528): the same line asked twice shows again. */
  seq?: number;
};

interface Props {
  target: CodeTarget | null;
  /** The session to use; the page's own unless a test gives one. */
  session?: CodeSession;
}

/** Opens the file `target` names, or the file of the symbol it names, at its line. */
async function resolve(target: CodeTarget): Promise<{ file: NodeRef; line: number | null } | null> {
  if (target.kind === "file") return { file: target, line: target.line ?? null };
  if (target.kind !== "symbol") return null;
  const o = await api.getOverview(target.id);
  return o.kind === "symbol" ? { file: o.file, line: o.startLine } : null;
}

export function CodeTab({ target, session: s = session }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const snap = useSyncExternalStore(s.subscribe, s.getSnapshot);
  const layout = useLayoutState();
  // Scrolling needs the editor visible and measured: do it after each render.
  useLayoutEffect(() => {
    s.flushScroll();
  });
  // A banner choice removes the button that had focus: put focus back in the
  // editor once it is visible again (#360), so Ctrl+S keeps working.
  const viewRef = useRef<EditorView | null>(null);
  const refocus = useRef<"resolved" | "compare" | null>(null);
  const pending = refocus.current;
  const bannerGone = snap.file?.conflict == null;
  const editorShown = !snap.comparing || snap.file?.conflict?.diskText == null;
  useEffect(() => {
    // Only once the choice has taken effect: the banner is gone, or Compare is closed.
    const ready = pending === "resolved" ? bannerGone && editorShown : pending === "compare" && editorShown;
    if (ready && viewRef.current) {
      refocus.current = null;
      viewRef.current.focus();
    }
  });
  // A flag left over from another file's choice must not pull focus later.
  useEffect(() => {
    refocus.current = null;
  }, [snap.active]);
  const [windowWidth, setWindowWidth] = useState(window.innerWidth);
  useEffect(() => {
    const on = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", on);
    return () => window.removeEventListener("resize", on);
  }, []);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const view = new EditorView({
      parent: el,
      state: EditorState.create({ doc: "", extensions: editorExtensions() }),
    });
    s.attach(view);
    viewRef.current = view;
    // Ctrl/Cmd+Enter in the editor opens this file at the cursor (#146).
    const unregister = registerCursorProvider(() => {
      const file = s.getSnapshot().active;
      if (file == null || !view.hasFocus) return null;
      const head = view.state.selection.main.head;
      const line = view.state.doc.lineAt(head);
      return { node: file, line: line.number, column: head - line.from + 1 };
    });
    return () => {
      unregister();
      s.detach(view);
      viewRef.current = null;
      view.destroy();
    };
  }, [s]);

  const targetId = target ? `${target.id}:${target.line ?? ""}:${target.seq ?? ""}` : null;
  useEffect(() => {
    if (!target) return;
    let live = true;
    resolve(target)
      .then((r) => (live && r ? s.show(r.file, r.line) : undefined))
      .catch((e: unknown) => console.error("atlas: could not show the code", e));
    return () => {
      live = false;
    };
    // The target's id is its identity; the rest follows it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [targetId, s]);

  const max = maxWidth(windowWidth);
  const isWide = layout.inspectorWidth >= max;
  const toggleWidth = () => {
    if (isWide) {
      setLayout({ inspectorWidth: widenedFrom ?? DEFAULT_WIDTH });
    } else {
      widenedFrom = layout.inspectorWidth;
      setLayout({ inspectorWidth: max, inspectorCollapsed: false });
    }
  };

  // Edits made in Compare go back to the tab, unless a Reload replaced its text.
  const closeCompare = (node: string, base: string) => (changes: ChangeSet) => s.applyCompareEdits(node, base, changes);
  const reload = (node: string) => {
    refocus.current = "resolved";
    void s.reload(node).catch(() => {
      refocus.current = null;
    });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key.toLowerCase() !== "s" || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
    // The editor's own Ctrl/Cmd+S already saved; elsewhere in the panel save here.
    if (!e.defaultPrevented) void s.save();
    e.preventDefault();
    e.stopPropagation();
  };

  const meta = snap.meta;
  const file = snap.file;
  const noText = meta != null && !meta.hasText;
  const reason = meta?.readOnly && meta.hasText ? t.readOnly[meta.readOnly] : null;
  const active = snap.active;
  const comparing = snap.comparing && file?.conflict?.diskText != null && active != null;
  return (
    <div className="code-tab-body" data-testid="code-tab" data-open-ms={snap.openMs?.toFixed(1)} onKeyDown={onKeyDown}>
      <div className="code-toolbar">
        {snap.tabs.length > 0 ? (
          <TabStrip
            tabs={snap.tabs}
            active={snap.active}
            onSelect={(n) => s.activate(n)}
            onClose={(n) => s.requestClose(n)}
          />
        ) : (
          <p className="quiet code-empty">{t.nothingOpen}</p>
        )}
        {file?.editable && (
          <button
            type="button"
            className="code-save"
            disabled={file.saving || !(file.dirty || file.deleted)}
            onClick={() => void s.save()}
          >
            {file.saving ? t.saving : t.save}
          </button>
        )}
        <button
          type="button"
          className="code-widen"
          aria-pressed={isWide}
          aria-label={isWide ? t.narrow : t.widen}
          title={isWide ? t.narrow : t.widen}
          onClick={toggleWidth}
        >
          <span aria-hidden="true">{isWide ? "⇥" : "⇤"}</span>
        </button>
      </div>
      {snap.notice && (
        <p className="code-notice" role="status">
          {snap.notice === "allUnsaved" ? t.allUnsaved : t.failed}
        </p>
      )}
      {reason && (
        <p className="code-reason" data-testid="code-reason">
          {reason}
        </p>
      )}
      {file?.editable && !file.conflict && (
        <p className="code-help" data-testid="code-help">
          {t.editHelp}
        </p>
      )}
      <p className="code-note" role="status" data-testid="code-note">
        {file?.note ? noteText(file.note) : ""}
      </p>
      {file?.conflict && active != null && (
        <ConflictBar
          file={file}
          comparing={comparing}
          onReload={() => reload(active)}
          onKeepMine={() => {
            refocus.current = "resolved";
            s.keepMine(active);
          }}
          onCompare={(open) => {
            refocus.current = open ? null : "compare";
            s.compare(open);
          }}
        />
      )}
      {noText && meta && <BinaryInfo meta={meta} />}
      {comparing && file?.conflict?.diskText != null && active != null && (
        <CompareBox session={s} node={active} disk={file.conflict.diskText} onClose={closeCompare} />
      )}
      <div
        ref={host}
        className="code-editor"
        hidden={noText || snap.active == null || comparing}
        role="region"
        aria-label={meta ? t.editorLabel(meta.name) : undefined}
      />
    </div>
  );
}

/** The compare view, with the user's text as it was when Compare opened. */
function CompareBox(p: {
  session: CodeSession;
  node: string;
  disk: string;
  onClose: (node: string, base: string) => (changes: ChangeSet) => void;
}) {
  const [base] = useState(() => p.session.activeText() ?? "");
  return <CompareView disk={p.disk} mine={base} onClose={p.onClose(p.node, base)} />;
}

function noteText(note: FileNote): string {
  switch (note.kind) {
    case "saved":
      return t.saved;
    case "reloaded":
      return t.reloaded;
    case "deletedOnDisk":
      return t.deletedOnDisk;
    case "saveFailed":
      return t.saveFailed;
    case "jumped":
      return t.jumpedTo(note.line);
    case "refused":
      return t.refused[note.reason];
  }
}

interface BarProps {
  file: ActiveFile;
  comparing: boolean;
  onReload: () => void;
  onKeepMine: () => void;
  onCompare: (open: boolean) => void;
}

/** Reload, keep mine or compare: nothing is overwritten until one is chosen (SDD 13.1). */
function ConflictBar({ file, comparing, onReload, onKeepMine, onCompare }: BarProps) {
  const c = file.conflict;
  if (!c) return null;
  return (
    <div className="code-bar" role="alert" data-testid="code-conflict">
      <p>{c.deleted ? t.deletedWithEdits : t.changedOnDisk}</p>
      {!c.deleted && (
        <button type="button" title={t.reloadHint} onClick={onReload}>
          {t.reload}
        </button>
      )}
      <button type="button" title={t.keepMineHint} onClick={onKeepMine}>
        {t.keepMine}
      </button>
      {!c.deleted && (
        <button type="button" disabled={c.diskText == null} onClick={() => onCompare(!comparing)}>
          {comparing ? t.closeCompare : c.diskText == null ? t.compareLoading : t.compare}
        </button>
      )}
    </div>
  );
}
