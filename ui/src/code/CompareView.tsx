// Compare (#144, SDD 13.1 "File changed on disk while open"): the text on
// disk beside the user's text, in CodeMirror's merge view. The disk side is
// read-only; edits on the user's side go back into the tab's own state as
// one change when the view closes, so the tab keeps one undo history. Both
// editors get the page's style nonce and are destroyed with the view.

import { useEffect, useRef } from "react";
import { ChangeSet } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { MergeView } from "@codemirror/merge";
import { codeStrings as t } from "../strings.ts";
import { readOnlyExtensions } from "./editorSetup.ts";

interface Props {
  /** The text on disk now. */
  disk: string;
  /** The user's text. */
  mine: string;
  /** Called once, when the view closes, with the edits made on the user's side. */
  onClose: (changes: ChangeSet) => void;
}

export function CompareView({ disk, mine, onClose }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const done = useRef(onClose);
  done.current = onClose;
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    let changes = ChangeSet.empty(mine.length);
    const view = new MergeView({
      parent: el,
      a: { doc: disk, extensions: readOnlyExtensions() },
      // The user's side takes edits; a listener collects them.
      b: {
        doc: mine,
        extensions: [
          ...readOnlyExtensions(undefined, false),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) changes = changes.compose(u.changes);
          }),
        ],
      },
      gutter: true,
      highlightChanges: true,
      collapseUnchanged: { margin: 3, minSize: 6 },
    });
    view.a.dom.setAttribute("aria-label", t.compareDisk);
    view.b.dom.setAttribute("aria-label", t.compareMine);
    return () => {
      view.destroy();
      done.current(changes);
    };
    // Built once per opening: the texts are those at the time Compare was chosen.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <div className="code-compare" data-testid="code-compare">
      <div className="code-compare-heads" aria-hidden="true">
        <span>{t.compareDisk}</span>
        <span>{t.compareMine}</span>
      </div>
      <div ref={host} className="code-compare-host" />
    </div>
  );
}
