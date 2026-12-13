// The inspector's Code tab (#143, SDD 13.1): the selected file's source in
// CodeMirror 6, read-only, with the open files as tabs. One `EditorView` is
// drawn for the tab's life; the files' states live in the session, so a tab
// switch keeps scroll and selection.

import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { api, type NodeRef } from "../api/client.ts";
import { registerCursorProvider } from "../editor/openInEditor.ts";
import { setLayout } from "../state/store.ts";
import { useLayoutState } from "../state/selectors.ts";
import { DEFAULT_WIDTH, maxWidth } from "../regions/inspectorSize.ts";
import { codeStrings as t } from "../strings.ts";
import { BinaryInfo } from "./BinaryInfo.tsx";
import { editorExtensions } from "./editorSetup.ts";
import { codeSession as session, type CodeSession } from "./session.ts";
import { TabStrip } from "./TabStrip.tsx";
import "./code.css";

/** The width before "widen", kept for the page's life so "narrow" goes back to it. */
let widenedFrom: number | null = null;

/** A file or a symbol to show; a symbol opens its file at its first line. */
export type CodeTarget = Pick<NodeRef, "id" | "kind" | "name" | "path">;

interface Props {
  target: CodeTarget | null;
  /** The session to use; the page's own unless a test gives one. */
  session?: CodeSession;
}

/** Opens the file `target` names, or the file of the symbol it names, at its line. */
async function resolve(target: CodeTarget): Promise<{ file: NodeRef; line: number | null } | null> {
  if (target.kind === "file") return { file: target, line: null };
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
      view.destroy();
    };
  }, [s]);

  const targetId = target?.id ?? null;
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

  const meta = snap.meta;
  const noText = meta != null && !meta.hasText;
  const reason = meta?.readOnly && meta.hasText ? t.readOnly[meta.readOnly] : null;
  return (
    <div className="code-tab-body" data-testid="code-tab" data-open-ms={snap.openMs?.toFixed(1)}>
      <div className="code-toolbar">
        {snap.tabs.length > 0 ? (
          <TabStrip tabs={snap.tabs} active={snap.active} onSelect={(n) => s.activate(n)} onClose={(n) => s.close(n)} />
        ) : (
          <p className="quiet code-empty">{t.nothingOpen}</p>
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
      {noText && meta && <BinaryInfo meta={meta} />}
      <div
        ref={host}
        className="code-editor"
        hidden={noText || snap.active == null}
        role="region"
        aria-label={meta ? t.editorLabel(meta.name) : undefined}
      />
    </div>
  );
}
