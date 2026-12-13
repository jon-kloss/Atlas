// Ctrl+Enter / Cmd+Enter anywhere in the page opens the selection in the
// editor (#146, SDD 10). The page is what forwards map keys, so one window
// listener covers the map and every panel. It runs in the capture phase so a
// code editor's own binding for the chord does not also fire.

import { useEffect } from "react";
import { api } from "../api/client.ts";
import { atlasStore } from "../state/store.ts";
import { currentCursor, isOpenKey, openNode, canOpenInEditor } from "./openInEditor.ts";

export function OpenInEditorKey() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!isOpenKey(e)) return;
      const node = atlasStore.getState().mirror?.selection ?? null;
      if (!canOpenInEditor(node)) return;
      e.preventDefault();
      e.stopPropagation();
      void openNode(api, node, currentCursor());
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  return null;
}
