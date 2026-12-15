import test from "node:test";
import assert from "node:assert/strict";
import { middleEllipsis, segmentLabel, segments, shown, segmentName, rungName } from "./crumbs.ts";
import type { NodeRef } from "../../api/bindings.ts";

const node = (kind: NodeRef["kind"], name: string, path: string | null = null): NodeRef => ({
  id: "0000000000000001",
  kind,
  name,
  path,
});

test("middleEllipsis leaves short text alone and keeps both ends of long text", () => {
  assert.equal(middleEllipsis("main.rs", 18), "main.rs");
  assert.equal(middleEllipsis("abcdefghij", 10), "abcdefghij");
  const cut = middleEllipsis("src/very/long/path/to/file.rs", 11);
  assert.equal(Array.from(cut).length, 11);
  assert.ok(cut.startsWith("src/v") && cut.endsWith("ile.rs".slice(-5)) && cut.includes("…"));
  assert.equal(middleEllipsis("abcdef", 1), "…");
  assert.equal(middleEllipsis("abcdef", 0), "…");
  assert.equal(middleEllipsis("abcdef", 2), "a…");
});

test("middleEllipsis counts characters, not UTF-16 units", () => {
  const text = "日本語のファイル名前😀😀😀😀.ts";
  const cut = middleEllipsis(text, 8);
  assert.equal(Array.from(cut).length, 8);
  assert.ok(!/[\ud800-\udbff](?![\udc00-\udfff])/.test(cut), "no split surrogate pair");
  assert.equal(middleEllipsis("😀😀😀😀😀", 5), "😀😀😀😀😀");
});

test("middleEllipsis keeps markup characters as plain characters", () => {
  assert.equal(middleEllipsis("<img src=x onerror=alert(1)>.ts", 10).length <= 20, true);
  assert.equal(middleEllipsis("<b>", 10), "<b>");
});

test("a module shows its path inside its unit", () => {
  const unit = node("unit", "web", "packages/web");
  assert.equal(segmentLabel(node("module", "api", "packages/web/src/api"), unit), "src/api");
  assert.equal(segmentLabel(node("module", "src", "src"), node("unit", "small", null)), "src");
  assert.equal(segmentLabel(node("module", "api", "other/api"), unit), "other/api");
  assert.equal(segmentLabel(node("module", "api", null), unit), "api");
  assert.equal(segmentLabel(node("file", "main.rs", "src/main.rs")), "main.rs");
  // A path that only starts with the unit's text is not inside it.
  assert.equal(segmentLabel(node("module", "x", "packages/webby/x"), unit), "packages/webby/x");
});

test("segments are outermost first and missing ones are absent", () => {
  assert.deepEqual(segments({ level: "systems" }), []);
  const s = segments({
    level: "symbols",
    unit: node("unit", "small"),
    file: node("file", "main.rs", "src/main.rs"),
    symbol: null,
  });
  assert.deepEqual(
    s.map((x) => [x.kind, x.level, x.label]),
    [
      ["unit", "modules", "small"],
      ["file", "symbols", "main.rs"],
    ],
  );
});

test("the last segment is cut least", () => {
  const long = "x".repeat(200);
  const s = segments({ level: "files", unit: node("unit", long), file: node("file", long, long) });
  assert.equal(Array.from(shown(s[0], false)).length, 18);
  assert.equal(Array.from(shown(s[1], true)).length, 36);
});

test("accessible names name the full text and the level", () => {
  const [seg] = segments({ level: "files", module: node("module", "api", "src/api") });
  assert.equal(segmentName(seg), "Zoom to module src/api");
  assert.equal(rungName("files"), "Jump to Files level");
});

test("a unit named like the repository is not repeated after the badge (#489)", () => {
  const loc = {
    level: "symbols" as const,
    unit: node("unit", "ripgrep"),
    file: node("file", "main.rs", "src/main.rs"),
    symbol: null,
  };
  assert.deepEqual(segments(loc, "ripgrep").map((x) => x.kind), ["file"]);
  assert.deepEqual(segments({ level: "modules", unit: loc.unit }, "ripgrep").map((x) => x.kind), ["unit"]);
  assert.deepEqual(segments(loc, "other").map((x) => x.kind), ["unit", "file"]);
});
