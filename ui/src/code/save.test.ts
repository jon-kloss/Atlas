// The editor side of "save writes exactly" (#144): for each fixture case the
// editor, set up as the Code tab sets it up, turns `before` into exactly
// `after` when the keys are pressed (end of a line, Enter, typing). The Rust
// side saves `after` through the real command and checks the bytes
// (crates/atlas-app/src/api/tests.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { EditorSelection, EditorState, type Transaction } from "@codemirror/state";
import { insertNewlineAndIndent } from "@codemirror/commands";
import { indentUnit } from "@codemirror/language";
import { detectIndent } from "./indent.ts";

interface Case {
  name: string;
  before: string;
  keys: { line: number; enter: boolean; type: string };
  after: string;
}

const fixture = JSON.parse(readFileSync(new URL("./save-fixture.json", import.meta.url), "utf8")) as { cases: Case[] };

for (const c of fixture.cases) {
  test(`editor output: ${c.name}`, () => {
    const indent = detectIndent(c.before);
    let state = EditorState.create({
      doc: c.before,
      extensions: [
        EditorState.lineSeparator.of("\n"),
        EditorState.tabSize.of(indent.tabSize),
        indentUnit.of(indent.unit),
      ],
    });
    const dispatch = (tr: Transaction) => void (state = tr.state);
    const end = state.doc.line(c.keys.line).to;
    dispatch(state.update({ selection: EditorSelection.cursor(end) }));
    if (c.keys.enter) assert.equal(insertNewlineAndIndent({ state, dispatch }), true);
    dispatch(state.update(state.replaceSelection(c.keys.type), { userEvent: "input.type" }));
    assert.equal(state.doc.toString(), c.after);
  });
}
