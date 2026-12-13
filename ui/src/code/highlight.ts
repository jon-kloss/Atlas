// Highlight decorations from Rust's spans (#143, #140). A span names a class
// (`keyword`, `string`, ...) and a range of editor offsets, which are UTF-16
// code units into the same text CodeMirror holds, so they map one to one.
// Colours come from the `--tok-*` tokens through `.tok-<class>` rules in
// code.css; no grammar runs in the page.

import { StateEffect, StateField, RangeSetBuilder, type Extension } from "@codemirror/state";
import { Decoration, EditorView, type DecorationSet } from "@codemirror/view";
import type { SpansFrame } from "../api/frame.ts";

const marks = new Map<string, Decoration>();
/** One shared mark per class; names are limited to lower-case letters and hyphens. */
function markFor(name: string): Decoration | null {
  if (!/^[a-z][a-z-]{0,31}$/.test(name)) return null;
  let m = marks.get(name);
  if (!m) {
    m = Decoration.mark({ class: `tok-${name}` });
    marks.set(name, m);
  }
  return m;
}

/**
 * The decorations for `spans` in a document of `docLength` units. Rows that
 * are out of order, empty or past the end of the document are skipped, never
 * thrown on: a stale answer must not break the editor.
 */
export function spanDecorations(spans: SpansFrame, docLength: number): DecorationSet {
  const b = new RangeSetBuilder<Decoration>();
  let at = 0;
  const { starts, ends, classes } = spans;
  for (let i = 0; i < starts.length; i++) {
    const from = starts[i];
    const to = Math.min(ends[i], docLength);
    if (from < at || from >= to) continue;
    const mark = markFor(spans.meta.classNames[classes[i]] ?? "");
    if (!mark) continue;
    b.add(from, to, mark);
    at = to;
  }
  return b.finish();
}

/** Sends fresh spans to the editor. */
export const setSpans = StateEffect.define<SpansFrame>();

const field = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    // Until fresh spans arrive the old ones follow the edits (#144).
    value = value.map(tr.changes);
    for (const e of tr.effects) if (e.is(setSpans)) value = spanDecorations(e.value, tr.newDoc.length);
    return value;
  },
  provide: (f) => EditorView.decorations.from(f),
});

export const highlightExtension: Extension = field;
