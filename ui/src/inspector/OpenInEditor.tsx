// The "Open in editor" button in the inspector header (#146, #138's
// `actions` slot). It does what Ctrl/Cmd+Enter does; for a module or
// district it is disabled and says why.

import { EditorPicker } from "../editor/EditorPicker.tsx";
import { useId } from "react";
import { api } from "../api/client.ts";
import type { NodeRef } from "../api/client.ts";
import { currentCursor, disabledReason, openNode } from "../editor/openInEditor.ts";
import { editorStrings as t } from "../strings.ts";

export function OpenInEditor({ node }: { node: NodeRef }) {
  const reason = disabledReason(node);
  const reasonId = useId();
  return (
    <>
      <button
        type="button"
        className="inspector-action"
        data-testid="open-in-editor"
        disabled={reason != null}
        aria-describedby={reason != null ? reasonId : undefined}
        title={reason ?? t.buttonTitle}
        onClick={() => void openNode(api, node, currentCursor())}
      >
        {t.open}
      </button>
      <EditorPicker />
      {reason != null && (
        <span id={reasonId} className="inspector-action-reason">
          {reason}
        </span>
      )}
    </>
  );
}
