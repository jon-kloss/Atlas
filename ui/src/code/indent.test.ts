// detectIndent (#144): tabs, or the most common leading-space step of 2, 4 or 8.

import { test } from "node:test";
import assert from "node:assert/strict";
import { DEFAULT_INDENT, detectIndent } from "./indent.ts";

test("tabs", () => {
  assert.deepEqual(detectIndent("fn a() {\n\tlet x = 1;\n\tif x {\n\t\ty();\n\t}\n}\n"), { unit: "\t", tabSize: 4 });
});

test("two, four and eight spaces", () => {
  assert.deepEqual(detectIndent("a:\n  b:\n    c: 1\n  d: 2\n"), { unit: "  ", tabSize: 2 });
  assert.deepEqual(detectIndent("def f():\n    if x:\n        y()\n    return 1\n"), { unit: "    ", tabSize: 4 });
  assert.deepEqual(detectIndent("int f() {\n        g();\n        h();\n}\n"), { unit: " ".repeat(8), tabSize: 8 });
});

test("the most common step wins; a tie goes to the smaller", () => {
  // Steps: 4, 4, 4, 8 (a continuation line) and back.
  const text = "a\n    b\n        c\n    d\n            continued\n    e\n";
  assert.equal(detectIndent(text).unit, "    ");
  assert.equal(detectIndent("a\n  b\n    c\n").unit, "  ");
});

test("CRLF text, blank lines and unindented files", () => {
  assert.equal(detectIndent("a {\r\n  b\r\n\r\n  c\r\n}\r\n").unit, "  ");
  assert.deepEqual(detectIndent("one\ntwo\n\nthree\n"), DEFAULT_INDENT);
  assert.deepEqual(detectIndent(""), DEFAULT_INDENT);
  // Odd steps (alignment) are not indentation units.
  assert.deepEqual(detectIndent("a(b,\n   c)\n"), DEFAULT_INDENT);
});
