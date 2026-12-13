// The extension list of the read-only code view (#143). No language or
// grammar package: colour comes from Rust's spans (highlight.ts). Editing
// extensions arrive with #144; this list is built so they can be added.

import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, drawSelection, highlightSpecialChars, lineNumbers } from "@codemirror/view";
import { defaultKeymap } from "@codemirror/commands";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { keymap } from "@codemirror/view";
import { highlightExtension } from "./highlight.ts";

/**
 * Colours and sizes come from CSS variables, so a theme change needs no new
 * state. `EditorView.theme` styles are injected by CodeMirror at run time
 * (see `nonce` below).
 */
const theme = EditorView.theme({
  "&": {
    height: "100%",
    color: "var(--text)",
    backgroundColor: "transparent",
    fontSize: "var(--text-sm)",
  },
  ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "1.5", overflow: "auto" },
  ".cm-content": { caretColor: "var(--accent)" },
  ".cm-gutters": {
    backgroundColor: "transparent",
    color: "var(--quiet-text)",
    border: "0",
    borderRight: "1px solid var(--border)",
  },
  "&.cm-focused": { outline: "2px solid var(--focus-ring)", outlineOffset: "-2px" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": {
    backgroundColor: "color-mix(in srgb, var(--accent) 28%, transparent)",
  },
  ".cm-specialChar": { color: "var(--used-by)" },
});

/** The nonce Tauri put on the page's `<style>` element, or "" (dev server, tests). */
export function pageStyleNonce(doc: Document = document): string {
  try {
    const style = doc.querySelector<HTMLStyleElement>("style[nonce]") ?? doc.querySelector<HTMLStyleElement>("style");
    return style?.nonce ?? "";
  } catch {
    return "";
  }
}

/**
 * Extensions for one open file. `\n` is the only line separator: Rust turned
 * uniform `\r\n` and `\r` files into `\n`, and a mixed file keeps its `\r`,
 * which must stay in the text and show as a marker (jon-kloss's note on
 * #142), so CodeMirror must not split lines on it.
 */
export function editorExtensions(nonce: string = pageStyleNonce()): Extension[] {
  return [
    EditorState.readOnly.of(true),
    // Editable stays on so the view takes focus and the caret keys move and
    // select (SDD 17.4); `readOnly` stops every change.
    EditorState.lineSeparator.of("\n"),
    EditorState.allowMultipleSelections.of(false),
    EditorState.tabSize.of(4),
    lineNumbers(),
    drawSelection(),
    // The defaults mark control characters, so a stray `\r` in a mixed-ending file shows.
    highlightSpecialChars(),
    highlightSelectionMatches(),
    keymap.of([...defaultKeymap, ...searchKeymap]),
    highlightExtension,
    theme,
    ...(nonce ? [EditorView.cspNonce.of(nonce)] : []),
  ];
}
