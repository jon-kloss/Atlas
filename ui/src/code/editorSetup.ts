// The extension lists of the code view: read-only (#143) and editable
// (#144). No language or grammar package: colour comes from Rust's spans
// (highlight.ts), and with no language a new line keeps the indentation of
// the line above (`insertNewlineAndIndent` falls back to it). No completion,
// linting or formatting (SDD 13.1).

import { EditorState, type Extension } from "@codemirror/state";
import {
  EditorView,
  crosshairCursor,
  drawSelection,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
} from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, indentOnInput, indentUnit } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { highlightExtension } from "./highlight.ts";
import type { Indent } from "./indent.ts";
import { jumpMark, jumpMarkTheme } from "./jumpMark.ts";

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
  ".cm-matchingBracket, &.cm-focused .cm-matchingBracket": {
    backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)",
    outline: "1px solid var(--accent)",
  },
  ".cm-nonmatchingBracket, &.cm-focused .cm-nonmatchingBracket": {
    outline: "1px solid var(--used-by)",
  },
  ".cm-panels": { backgroundColor: "var(--panel-opaque)", color: "var(--text)" },
  ".cm-panels-top": { borderBottom: "1px solid var(--border)" },
  ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)" },
  ".cm-searchMatch-selected": { backgroundColor: "color-mix(in srgb, var(--accent) 45%, transparent)" },
  ".cm-textfield, .cm-button": {
    font: "inherit",
    fontSize: "var(--text-sm)",
    color: "var(--text)",
    backgroundColor: "transparent",
    backgroundImage: "none",
    border: "1px solid var(--border)",
    borderRadius: "var(--radius-sm)",
  },
  ".cm-button:hover": { backgroundColor: "var(--hover)" },
  ".cm-textfield:focus, .cm-button:focus-visible": { outline: "2px solid var(--focus-ring)", outlineOffset: "1px" },
  ".cm-panel.cm-search label": { color: "var(--quiet-text)", fontSize: "var(--text-sm)" },
  ".cm-panel.cm-search [name=close]": { color: "var(--quiet-text)" },
  ...jumpMarkTheme,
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
  return readOnlyExtensions(nonce);
}

/**
 * The read-only view (#143): too-large and not-UTF-8 files. `readOnly`
 * false gives the same plain view that takes edits (the compare view's
 * side of the user's text, #144).
 */
export function readOnlyExtensions(nonce: string = pageStyleNonce(), readOnly = true): Extension[] {
  return [
    EditorState.readOnly.of(readOnly),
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
    jumpMark,
    theme,
    ...(nonce ? [EditorView.cspNonce.of(nonce)] : []),
  ];
}

/** What the editable view calls back into. */
export interface EditHooks {
  /** Ctrl+S or Cmd+S in the editor (never reaches the system or the map). */
  save: () => void;
  /** Every update of the editor; the session tracks unsaved state with it. */
  update: (update: import("@codemirror/view").ViewUpdate) => void;
}

/**
 * The editable view (#144, SDD 13.1): undo history, several cursors
 * (Alt-click or Mod-click adds one, Alt-drag selects a rectangle), bracket
 * matching, indentation kept on a new line, and search and replace in the
 * file (Mod-f). Tab indents once the user has typed; Esc then Tab moves
 * focus out (CodeMirror's tab focus mode, see the session).
 */
export function editableExtensions(indent: Indent, hooks: EditHooks, nonce: string = pageStyleNonce()): Extension[] {
  return [
    EditorState.lineSeparator.of("\n"),
    EditorState.allowMultipleSelections.of(true),
    EditorState.tabSize.of(indent.tabSize),
    indentUnit.of(indent.unit),
    lineNumbers(),
    history(),
    drawSelection(),
    rectangularSelection(),
    crosshairCursor(),
    highlightSpecialChars(),
    bracketMatching(),
    indentOnInput(),
    highlightSelectionMatches(),
    search({ top: true }),
    keymap.of([
      { key: "Mod-s", run: () => (hooks.save(), true), preventDefault: true },
      ...searchKeymap,
      ...historyKeymap,
      ...defaultKeymap,
      indentWithTab,
    ]),
    EditorView.updateListener.of(hooks.update),
    highlightExtension,
    jumpMark,
    theme,
    ...(nonce ? [EditorView.cspNonce.of(nonce)] : []),
  ];
}
