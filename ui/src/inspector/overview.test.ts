import assert from "node:assert/strict";
import { test } from "node:test";
import type { NodeListFrame } from "../api/client.ts";
import {
  createLatest,
  formatBytes,
  formatCount,
  formatCountText,
  languageRows,
  kindOfFileLabel,
  lensLine,
  middleEllipsis,
  rankedRowsOf,
  sharePercent,
  sharePercents,
  startsGroup,
  symbolRowsOf,
} from "./overview.ts";

test("counts and sizes read the same on every machine", () => {
  assert.equal(formatCount(1234567), "1,234,567");
  assert.equal(formatBytes(900), "900 B");
  assert.equal(formatBytes(1536), "1.5 KB");
  assert.equal(formatBytes(90_000), "88 KB");
  assert.equal(formatBytes(5 * 1024 * 1024), "5.0 MB");
});

test("every kind of file names its shape", () => {
  assert.equal(kindOfFileLabel("source"), "Source, tower");
  assert.equal(kindOfFileLabel("test"), "Test, tower with hatched roof");
  assert.equal(kindOfFileLabel("asset"), "Asset, drum");
});

test("the Size lens says lines for text and bytes for an asset; Structure says nothing", () => {
  assert.equal(lensLine({ lens: "size", value: 1200 }, "source"), "1,200 lines of code");
  assert.equal(lensLine({ lens: "size", value: 90_000 }, "asset"), "88 KB on disk");
  assert.equal(lensLine({ lens: "structure", value: 12 }, "source"), "Structure: 12 files that depend on it");
  assert.equal(
    lensLine({ lens: "unused", value: 40, class: "Possibly unused" }, "source"),
    "Unused: Possibly unused, 40 lines that could be removed",
  );
  assert.equal(lensLine({ lens: "size", value: null }, "source"), null);
});

test("a long path loses its middle, a short one is kept, code points stay whole", () => {
  assert.equal(middleEllipsis("src/main.rs"), "src/main.rs");
  const long = `${"a/".repeat(40)}file.rs`;
  const cut = middleEllipsis(long, 30);
  assert.equal(Array.from(cut).length, 30);
  assert.ok(cut.includes("…") && cut.endsWith("file.rs"));
  const emoji = "😀".repeat(100);
  assert.equal(Array.from(middleEllipsis(emoji, 20)).filter((c) => c === "😀").length, 19);
});

test("a symbol frame gives depth, kind, line and name", () => {
  const frame: NodeListFrame = {
    meta: { total: 3, valueUnit: "line" },
    rows: [
      { id: "0000000000000001", kind: "symbol", flags: (3 << 4) | 0, value: 1, name: "Counter" },
      { id: "0000000000000002", kind: "symbol", flags: (1 << 4) | 1, value: 6, name: "bump" },
      { id: "0000000000000003", kind: "symbol", flags: (15 << 4) | 0, value: 15, name: "?" },
    ],
  };
  const rows = symbolRowsOf(frame);
  assert.deepEqual(
    rows.map((r) => [r.name, r.subkind, r.depth, r.startLine]),
    [
      ["Counter", "struct", 0, 1],
      ["bump", "method", 1, 6],
      ["?", "function", 0, 15],
    ],
  );
});

test("a heavier rule goes above each class after the first row and after a class's methods", () => {
  const row = (subkind: string, depth: number) => ({
    id: "0",
    name: "n",
    subkind,
    startLine: 1,
    endLine: 1,
    depth,
  });
  const rows = [row("class", 0), row("method", 1), row("class", 0), row("method", 1), row("function", 0)];
  assert.deepEqual(
    rows.map((_, i) => startsGroup(rows, i)),
    [false, false, true, false, true],
  );
});

test("only the answer to the latest request is current", () => {
  const latest = createLatest();
  const a = latest.begin();
  const b = latest.begin();
  assert.equal(latest.current(a), false);
  assert.equal(latest.current(b), true);
});

test("counts sent as text keep every digit, beyond 2^53", () => {
  assert.equal(formatCountText("1234567"), "1,234,567");
  assert.equal(formatCountText("18446744073709551615"), "18,446,744,073,709,551,615");
  assert.equal(formatCountText("0"), "0");
  assert.equal(formatCountText("n/a"), "n/a");
});

test("shares are whole percents of the lines, and never divide by zero", () => {
  assert.equal(sharePercent("50", "200"), "25%");
  assert.equal(sharePercent("1", "1000"), "<1%");
  assert.equal(sharePercent("0", "1000"), "0%");
  assert.equal(sharePercent("5", "0"), "0%");
  assert.equal(sharePercent("9007199254740993", "18014398509481986"), "50%");
  assert.equal(sharePercent("x", "10"), "0%");
});

test("languages come with thousands, shares in text, in the order sent", () => {
  assert.deepEqual(
    languageRows(
      [
        { name: "Rust", files: 1200, lines: "90000" },
        { name: "Other", files: 3, lines: "0" },
      ],
      "100000",
    ),
    [
      { name: "Rust", files: "1,200", lines: "90,000", share: "90%" },
      { name: "Other", files: "3", lines: "0", share: "0%" },
    ],
  );
});

test("ranked rows keep Rust's order and take the path from the name", () => {
  const frame: NodeListFrame = {
    meta: { total: 9, valueUnit: "lines" },
    rows: [
      { id: "0000000000000007", kind: "file", flags: 0, value: 120, name: "a/b.rs" },
      { id: "0000000000000008", kind: "file", flags: 0, value: 0, name: "c.png" },
    ],
  };
  assert.deepEqual(rankedRowsOf(frame), [
    { id: "0000000000000007", path: "a/b.rs", value: 120 },
    { id: "0000000000000008", path: "c.png", value: 0 },
  ]);
});

test("language shares add up to 100 by largest remainder", () => {
  // ripgrep-like: 69.4% and 30.4% floor to 99.
  assert.deepEqual(sharePercents(["694", "304", "2"], "1000"), ["70%", "30%", "<1%"]);
  assert.deepEqual(sharePercents(["1", "1", "1"], "3"), ["34%", "33%", "33%"]);
  assert.deepEqual(sharePercents(["50", "50"], "100"), ["50%", "50%"]);
  // A share under 1% never takes a point from the others.
  assert.deepEqual(sharePercents(["995", "4", "1"], "1000"), ["100%", "<1%", "<1%"]);
  // Rows that do not sum to the total keep their own floors.
  assert.deepEqual(sharePercents(["50"], "200"), ["25%"]);
  assert.deepEqual(sharePercents(["x"], "10"), ["0%"]);
});
