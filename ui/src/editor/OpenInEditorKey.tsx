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
      if (!isOpenKey(e) || e.defaultPrevented) return;
      // Typing fields keep their own Ctrl+Enter, unless the code panel's
      // cursor is registered (#143): then the chord means "open here".
      const t = e.target as HTMLElement | null;
      if (t?.closest?.("dialog")) return;
      const typing = t?.closest?.("input, textarea, select, [contenteditable]") != null;
      const place = currentCursor();
      if (typing && place == null) return;
      const selected = atlasStore.getState().mirror?.selection ?? null;
      // The code panel's cursor names its own file.
      const node = place?.node != null ? { id: place.node, kind: "file" as const } : selected;
      if (!canOpenInEditor(node)) return;
      e.preventDefault();
      e.stopPropagation();
      void openNode(api, node, place);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  return null;
}
