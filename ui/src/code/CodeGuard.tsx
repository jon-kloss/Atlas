// The code panel's link to Rust's events (#144), mounted wherever the
// inspector is, whether or not the Code tab is showing: changes on disk to
// open files, the window's close requests and Rust's list of unsaved files.
// It also asks the panel's questions (close a tab, close the window).

import { useEffect, useRef, useSyncExternalStore } from "react";
import { Prompt } from "../components/Prompt.tsx";
import { atlasStore, type AtlasStore } from "../state/store.ts";
import { useCloseRequest, useDiskChange, useUnsaved } from "../state/selectors.ts";
import { codeStrings as t } from "../strings.ts";
import { codeSession, type CodeSession } from "./session.ts";

interface Props {
  session?: CodeSession;
  store?: AtlasStore;
}

export function CodeGuard({ session: s = codeSession, store = atlasStore }: Props) {
  const snap = useSyncExternalStore(s.subscribe, s.getSnapshot);
  const disk = useDiskChange(store);
  useEffect(() => {
    void s.onDiskChange(disk);
  }, [disk, s]);

  // Only requests made after this page started: an older one was answered.
  const closeRequest = useCloseRequest(store);
  const seenClose = useRef<number | null>(null);
  useEffect(() => {
    if (seenClose.current == null) {
      seenClose.current = closeRequest;
      return;
    }
    if (closeRequest === seenClose.current) return;
    seenClose.current = closeRequest;
    s.onCloseRequested();
  }, [closeRequest, s]);

  // After a reload of the page Rust may list files this page has no edits for.
  const unsaved = useUnsaved(store);
  useEffect(() => {
    s.reconcileUnsaved(unsaved);
  }, [unsaved, s]);

  const p = snap.prompt;
  if (p?.kind === "closeTab") {
    return (
      <Prompt
        title={t.closeTabTitle(p.name)}
        onCancel={() => void s.answerCloseTab("cancel")}
        actions={[
          { label: t.save, primary: true, onSelect: () => void s.answerCloseTab("save") },
          { label: t.discard, onSelect: () => void s.answerCloseTab("discard") },
          { label: t.cancel, onSelect: () => void s.answerCloseTab("cancel") },
        ]}
      >
        <p>{t.closeTabBody}</p>
      </Prompt>
    );
  }
  if (p?.kind === "closeWindow") {
    return (
      <Prompt
        title={t.closeWindowTitle}
        onCancel={() => void s.answerCloseWindow("cancel")}
        actions={[
          { label: t.saveAll, primary: true, onSelect: () => void s.answerCloseWindow("saveAll") },
          { label: t.discardAll, onSelect: () => void s.answerCloseWindow("discardAll") },
          { label: t.cancel, onSelect: () => void s.answerCloseWindow("cancel") },
        ]}
      >
        <p>{t.closeWindowBody(p.names.length)}</p>
        <ul>
          {p.names.map((name, i) => (
            <li key={`${i}:${name}`}>{name}</li>
          ))}
        </ul>
      </Prompt>
    );
  }
  return null;
}
