// The code panel's link to Rust's events (#144), mounted once at the root
// of the page that holds the inspector, collapsed or not, whatever is
// selected: changes on disk to
// open files, the window's close requests and Rust's list of unsaved files.
// It also asks the panel's questions (close a tab, close the window).

import { useEffect, useSyncExternalStore } from "react";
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

  // The session remembers the requests it saw, so a remount loses none.
  const closeRequest = useCloseRequest(store);
  const unsaved = useUnsaved(store);
  useEffect(() => {
    s.observeCloseRequest(closeRequest, store.getState().mirror?.unsaved ?? []);
  }, [closeRequest, s, store]);

  // After a reload of the page Rust may list files this page has no edits for.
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
