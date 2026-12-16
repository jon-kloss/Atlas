// The line a code request asked for (#601): a line background that stays
// until the user moves the cursor or edits, or another request replaces it.
// The cursor sits on the line too, so the gutter shows it without colour alone.
import { RangeSetBuilder, StateEffect, StateField } from "@codemirror/state";
import { Decoration, EditorView, GutterMarker, gutterLineClass } from "@codemirror/view";

/** Marks `pos` (the start of a line) as the requested line. */
export const setJumpMark = StateEffect.define<number>();

class JumpGutter extends GutterMarker {
  override elementClass = "cm-jump-gutter";
}
const gutterMark = new JumpGutter();
const lineMark = Decoration.line({ class: "cm-jump-line" });

/** The start of the marked line, or `null`. */
export const jumpMark = StateField.define<number | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setJumpMark)) return e.value;
    if (value == null) return null;
    // A cursor move or an edit by the user ends the mark.
    return tr.selection || tr.docChanged ? null : value;
  },
  provide: (f) => [
    EditorView.decorations.compute([f], (s) => {
      const pos = s.field(f);
      if (pos == null || pos > s.doc.length) return Decoration.none;
      const b = new RangeSetBuilder<Decoration>();
      b.add(pos, pos, lineMark);
      return b.finish();
    }),
    gutterLineClass.compute([f], (s) => {
      const pos = s.field(f);
      if (pos == null || pos > s.doc.length) return new RangeSetBuilder<GutterMarker>().finish();
      const b = new RangeSetBuilder<GutterMarker>();
      b.add(pos, pos, gutterMark);
      return b.finish();
    }),
  ],
});

/** Theme tokens only, both themes; the gutter number is bold and brighter. */
export const jumpMarkTheme = {
  ".cm-jump-line": { backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)" },
  ".cm-jump-gutter": { color: "var(--text)", fontWeight: "700" },
};
