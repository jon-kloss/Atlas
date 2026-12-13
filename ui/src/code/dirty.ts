// Unsaved state of an open file (#144). Pure: CodeMirror's `Text` only.
//
// A tab is unsaved while the editor's document differs from the document
// last read from or written to disk. Comparing documents, not counting
// edits, makes "type, then undo back" clean again.

import type { Text } from "@codemirror/state";

/**
 * Whether `doc` holds edits that are not on disk. `saved` is the document
 * last read or written; `null` when there is nothing on disk to match (the
 * file was deleted and the user keeps theirs), so any text is unsaved.
 */
export function isDirty(doc: Text, saved: Text | null): boolean {
  if (saved == null) return true;
  return doc.length !== saved.length || !doc.eq(saved);
}
