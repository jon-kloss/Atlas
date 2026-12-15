// The search box's pure parts (#466): query kinds, match runs, groups and
// the "show all" row, moving through the list, the command table and recent
// searches.
import { test } from "node:test";
import assert from "node:assert/strict";
import type { LensInfo, NameHit } from "../api/bindings.ts";
import { classify, matchRuns } from "./query.ts";
import { LANDMARKS, ROWS_PER_GROUP, buildGroups, flatRows, moveActive, rowNode } from "./model.ts";
import { addCounts, answerCount, listBottom, textCount, topicCount } from "./model.ts";
import {
  SOURCES,
  allCommands,
  commandScore,
  looksLikePath,
  matchCommands,
  scipPath,
  type CommandContext,
} from "./commands.ts";
import { MAX_RECENT, loadRecent, rememberRecent, repoKey, withRecent, type KeyValue } from "./recent.ts";

const hit = (n: number, kind: "file" | "symbol", text = `name${n}`): NameHit => ({
  id: n.toString(16).padStart(16, "0"),
  kind,
  text,
  field: "name",
  tier: "other",
  matched: [0],
  path: `src/${text}`,
  rank: 100 - n,
});

test("queries: empty, names, text, and the later-milestone prefixes", () => {
  assert.deepEqual(classify("   "), { kind: "empty" });
  assert.deepEqual(classify(" main "), { kind: "names", text: "main" });
  assert.deepEqual(classify("src/lib"), { kind: "names", text: "src/lib" });
  assert.deepEqual(classify("text: connect pool"), { kind: "text", text: "connect pool" });
  assert.deepEqual(classify("TEXT:x"), { kind: "text", text: "x" });
  for (const prefix of ["route:", "table:", "env:", "@"] as const) {
    assert.deepEqual(classify(`${prefix}users`), { kind: "later", prefix });
  }
  assert.deepEqual(classify("Route:/a"), { kind: "later", prefix: "route:" });
});

test("match runs split the text at the matched offsets and ignore bad ones", () => {
  assert.deepEqual(matchRuns("main.rs", [0, 1, 2]), [
    { text: "mai", hit: true },
    { text: "n.rs", hit: false },
  ]);
  assert.deepEqual(matchRuns("<b>", [1, 9, -1]), [
    { text: "<", hit: false },
    { text: "b", hit: true },
    { text: ">", hit: false },
  ]);
  assert.deepEqual(matchRuns("", [0]), []);
});

test("names split into Files, Symbols and Commands, eight each then Show all", () => {
  const hits = [...Array.from({ length: 11 }, (_, i) => hit(i, "file")), hit(20, "symbol"), hit(21, "symbol")];
  const groups = buildGroups({ hits, truncated: true, commands: [], recent: ["x"], empty: false, expanded: new Set() });
  assert.deepEqual(groups.map((g) => g.id), ["files", "symbols"]);
  const files = groups[0];
  assert.equal(files.rows.length, ROWS_PER_GROUP + 1);
  assert.deepEqual(files.rows[ROWS_PER_GROUP], { type: "more", key: "more-files", group: "files", hidden: 3 });
  // The answer was cut short: the note goes once, under the last group.
  assert.equal(files.more, false);
  assert.equal(groups[1].more, true);
  assert.equal(groups[1].rows.length, 2);
  // Back-end order is kept inside a group.
  assert.equal(rowNode(files.rows[0])?.id, hits[0].id);
  // Show all opens the group.
  const open = buildGroups({ hits, truncated: false, commands: [], recent: [], empty: false, expanded: new Set(["files"]) });
  assert.equal(open[0].rows.length, 11);
  assert.equal(flatRows(open).length, 13);
});

test("the empty box: recent searches, then the ten landmarks (files only)", () => {
  const hits = [hit(1, "symbol"), ...Array.from({ length: 14 }, (_, i) => hit(i + 2, "file"))];
  const groups = buildGroups({ hits, truncated: false, commands: [], recent: ["main", "lib"], empty: true, expanded: new Set() });
  assert.deepEqual(groups.map((g) => g.id), ["recent", "landmarks"]);
  assert.deepEqual(groups[0].rows.map((r) => (r.type === "recent" ? r.query : "")), ["main", "lib"]);
  assert.equal(groups[1].rows.length, LANDMARKS);
  assert.ok(groups[1].rows.every((r) => rowNode(r)?.kind === "file"));
  assert.deepEqual(buildGroups({ hits: [], truncated: false, commands: [], recent: [], empty: true, expanded: new Set() }), []);
});

test("moving: down and up wrap, pages and ends stop, an empty list has no row", () => {
  assert.equal(moveActive(-1, 5, "next"), 0);
  assert.equal(moveActive(4, 5, "next"), 0);
  assert.equal(moveActive(-1, 5, "prev"), 4);
  assert.equal(moveActive(0, 5, "prev"), 4);
  assert.equal(moveActive(2, 5, "first"), 0);
  assert.equal(moveActive(2, 5, "last"), 4);
  assert.equal(moveActive(0, 30, "pageDown"), ROWS_PER_GROUP);
  assert.equal(moveActive(28, 30, "pageDown"), 29);
  assert.equal(moveActive(3, 30, "pageUp"), 0);
  assert.equal(moveActive(9, 5, "next"), 0);
  assert.equal(moveActive(0, 0, "next"), -1);
});

const lens = (id: "structure" | "size", name: string): LensInfo =>
  ({ id, name, colourMeans: "", heightMeans: "", note: null, scale: { kind: "none" } }) as unknown as LensInfo;

function ctx(over: Partial<CommandContext> = {}): CommandContext & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    mode: "3d",
    theme: "night",
    lenses: [lens("structure", "Structure"), lens("size", "Size")],
    setMode: async (m) => void calls.push(`mode ${m}`),
    setTheme: async (t) => void calls.push(`theme ${t}`),
    setLens: async (l) => void calls.push(`lens ${l}`),
    fitAll: async () => void calls.push("fit"),
    openTool: (t) => void calls.push(`tool ${t}`),
    loadCustomLens: async (p) => {
      calls.push(`custom ${p}`);
      return { rows: 1, hasHeight: false };
    },
    query: "",
    ...over,
  };
}

test("the command table: map, lenses from list_lenses, the other theme", () => {
  const names = allCommands(ctx()).map((c) => c.name);
  assert.deepEqual(names, [
    "Switch to 2D",
    "Fit everything",
    "Lens: Structure",
    "Lens: Size",
    "Open the Lenses panel",
    "Load a custom lens (CSV or JSON)",
    "Theme: Blueprint",
    "Blast radius: what depends on the selection",
  ]);
  // The current mode and theme are not offered.
  const other = allCommands(ctx({ mode: "2d", theme: "blueprint" })).map((c) => c.name);
  assert.ok(other.includes("Switch to 3D") && other.includes("Theme: Night"));
  assert.ok(!other.includes("Switch to 2D") && !other.includes("Theme: Blueprint"));
  assert.equal(SOURCES.length, 6);
});

test("commands match by name start, word or keyword start, then inside the name", async () => {
  const all = allCommands(ctx());
  const fit = all.find((c) => c.id === "fit-all")!;
  assert.equal(commandScore("fit", fit), 3);
  assert.equal(commandScore("every", fit), 2);
  assert.equal(commandScore("home", fit), 2);
  assert.equal(commandScore("thing", fit), 1);
  // A scattered subsequence is no match (#492).
  assert.equal(commandScore("fte", fit), 0);
  assert.equal(commandScore("fe", fit), 0);
  assert.equal(commandScore("", fit), 0);
  assert.deepEqual(matchCommands("2d", all).map((c) => c.id), ["mode-2d"]);
  assert.deepEqual(matchCommands("lens", all).map((c) => c.id), ["lens-size", "lens-structure", "custom-lens-load", "tool-lenses"]);
  assert.deepEqual(matchCommands("dark", all), []);
  assert.deepEqual(matchCommands("zzz", all), []);
  const c = ctx();
  // The custom lens command needs a typed path: its own test below.
  for (const cmd of allCommands(c).filter((x) => x.id !== "custom-lens-load")) await cmd.run(c);
  assert.deepEqual(c.calls, ["mode 2d", "fit", "lens structure", "lens size", "tool lenses", "theme blueprint", "tool tools"]);
  assert.deepEqual(matchCommands("blue", all).map((x) => x.id), ["theme-blueprint"]);
  assert.ok(!matchCommands("blue", all).some((x) => x.id === "tool-tools"));
  assert.deepEqual(matchCommands("blast", all).map((x) => x.id), ["tool-tools"]);
});

test("the custom lens command takes a typed or pasted path (#561)", async () => {
  // No path: the command is listed, runs inline and says what to type.
  const bare = allCommands(ctx()).find((c) => c.id === "custom-lens-load")!;
  assert.equal(bare.inline, true);
  assert.deepEqual(matchCommands("custom", allCommands(ctx())).map((c) => c.id), ["custom-lens-load"]);
  assert.throws(() => bare.run(ctx()), /full path/);
  // A path: a command made from the query, whatever else the query matches.
  for (const path of ["/home/me/lens.csv", "~/lens.json", "C:\\data\\lens.csv", '"/with space/l.csv"']) {
    const c = ctx({ query: path });
    const found = matchCommands(path, allCommands(c));
    assert.deepEqual(found.map((x) => x.id), ["custom-lens-load"], path);
    assert.equal(found[0].name, `Load custom lens file: ${path}`);
    await found[0].run(c);
    assert.deepEqual(c.calls, [`custom ${path}`]);
  }
  assert.ok(!looksLikePath("lens.csv") && !looksLikePath("src/lib.rs") && !looksLikePath(""));
});

test("a SCIP index: ask for the path, use the one typed, stop using it (#457)", async () => {
  const scip = (query: string, inUse = false) => {
    const c = ctx({
      query,
      setQuery: (q) => void c.calls.push(`query ${q}`),
      scip: inUse
        ? { phase: "used", file: "index.scip", documents: 3, used: 3, empty: 0, stale: 0, reason: null, replaced: 0 }
        : null,
      useScipIndex: async (p) => void c.calls.push(`scip ${p}`),
    });
    return c;
  };
  assert.equal(scipPath("scip /a/b/index.scip"), "/a/b/index.scip");
  assert.equal(scipPath("SCIP  C:\\x\\i.scip "), "C:\\x\\i.scip");
  assert.equal(scipPath("/a/index.scip"), "/a/index.scip");
  assert.equal(scipPath("scip"), null);
  assert.equal(scipPath("main.rs"), null);
  // No path: the row puts "scip " in the box and leaves it open.
  let c = scip("sci");
  let [ask] = matchCommands("sci", allCommands(c));
  assert.equal(ask.id, "scip-ask");
  assert.equal(ask.keepOpen, true);
  await ask.run(c);
  assert.deepEqual(c.calls, ["query scip "]);
  // A path typed: the row names it and uses it.
  c = scip("scip /a/index.scip");
  const [use] = matchCommands("scip /a/index.scip", allCommands(c));
  assert.equal(use.name, "Use SCIP index: /a/index.scip");
  await use.run(c);
  assert.deepEqual(c.calls, ["scip /a/index.scip"]);
  c = scip("/a/index.scip");
  assert.deepEqual(matchCommands("/a/index.scip", allCommands(c)).map((x) => x.id), ["scip-use"]);
  // One in use: it can be forgotten.
  c = scip("scip", true);
  const forget = matchCommands("scip", allCommands(c)).find((x) => x.id === "scip-forget")!;
  assert.equal(forget.name, "Stop using the SCIP index index.scip");
  await forget.run(c);
  assert.deepEqual(c.calls, ["scip null"]);
});

function memory(): KeyValue & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

test("recent searches: newest first, no repeats, ten at most, per repository", () => {
  const store = memory();
  const a = repoKey("atlas", "~/src/atlas");
  const b = repoKey("atlas", "~/work/atlas");
  assert.notEqual(a, b);
  assert.match(a, /^atlas\.search\.recent\.v1:[0-9a-f]{8}$/);
  // The key never holds the path.
  assert.ok(!a.includes("src"));
  rememberRecent(store, a, "main");
  rememberRecent(store, a, " lib ");
  assert.deepEqual(rememberRecent(store, a, "main"), ["main", "lib"]);
  assert.deepEqual(loadRecent(store, b), []);
  for (let i = 0; i < 20; i++) rememberRecent(store, a, `q${i}`);
  assert.equal(loadRecent(store, a).length, MAX_RECENT);
  assert.equal(loadRecent(store, a)[0], "q19");
  assert.deepEqual(withRecent(["a"], "  "), ["a"]);
});

test("recent searches survive junk and failing storage", () => {
  const store = memory();
  store.data.set("k", "{not json");
  assert.deepEqual(loadRecent(store, "k"), []);
  store.data.set("k", JSON.stringify(["a", 3, null, "b"]));
  assert.deepEqual(loadRecent(store, "k"), ["a", "b"]);
  const failing: KeyValue = {
    getItem: () => {
      throw new Error("denied");
    },
    setItem: () => {
      throw new Error("full");
    },
  };
  assert.deepEqual(loadRecent(failing, "k"), []);
  assert.deepEqual(rememberRecent(failing, "k", "x"), ["x"]);
  assert.deepEqual(loadRecent(null, "k"), []);
});

test("the box sits at the window's centre when it fits, else in the span left free", async () => {
  const { searchPlace, BOX_WIDTH } = await import("./model.ts");
  // 1280 wide, identity to 260, inspector 420: the span is 272..848; centred
  // (380..900) would cover the inspector, so it is pushed left.
  assert.deepEqual(searchPlace(1280, 260, 420, 12, false), { left: 328, width: 520 });
  assert.deepEqual(searchPlace(1280, 260, 420, 12, true), searchPlace(1280, 260, 420, 12, false));
  // Inspector collapsed: centred in the window.
  assert.deepEqual(searchPlace(1280, 260, 36, 12, false), { left: 380, width: 520 });
  // An open tool panel (right edge 416) clears the left side too (#492).
  assert.deepEqual(searchPlace(1280, 260, 420, 12, false, 416), { left: 428, width: 420 });
  // Too narrow to clear it: the panel is ignored.
  assert.deepEqual(searchPlace(900, 260, 420, 12, false, 416), searchPlace(900, 260, 420, 12, false));
  assert.deepEqual(searchPlace(1280, 260, 420, 12, false, 0), searchPlace(1280, 260, 420, 12, false));
  // 1024 wide, identity to 406 (a file selected): span 418..592 is 174 wide, so the box takes it and ends before the inspector (#492).
  {
    const p = searchPlace(1024, 406, 420, 12, true);
    assert.ok(p.left + p.width <= 1024 - 420 - 12, `right edge ${p.left + p.width}`);
  }
  // Even when the span is under the minimum, the right edge stays clear.
  {
    const p = searchPlace(1024, 560, 420, 12, true);
    assert.ok(p.left + p.width <= 1024 - 420 - 12);
  }
  // 1024 wide: the span 272..592 is narrower than the box: it takes the span.
  assert.deepEqual(searchPlace(1024, 260, 420, 12, false), { left: 272, width: 320 });
  // A wide window: centred.
  assert.deepEqual(searchPlace(2560, 400, 420, 12, true), { left: 1020, width: 520 });
  // No room at all: never under the minimum.
  assert.equal(searchPlace(600, 400, 420, 12, false).width, BOX_WIDTH.min);
});

import { filterText, filterTopic, isKept, isTopicQuery, keptLabel, nameLight, textLight, topicLight } from "./kept.ts";

test("kept sets: tiers by strength, files once, names once", () => {
  const reason = { text: "r", strength: "strong" as const, node: "a", count: 1 };
  const topic = (file: string, strength: "strong" | "likely" | "mentioned") => ({ file, path: file, strength, reasons: [reason], moreReasons: 0 });
  const light = topicLight([topic("a", "strong"), topic("b", "likely"), topic("c", "mentioned")]);
  assert.deepEqual(light, { nodes: ["a", "b", "c"], tiers: [0, 1, 2] });
  const hit = (id: string, file: string, columns: ("ident" | "comment" | "string")[]) => ({ id, kind: "symbol" as const, name: id, path: "p", file, columns, lines: [], matchingLines: 0 });
  const hits = [hit("s1", "f1", ["ident"]), hit("s2", "f1", ["comment"]), hit("s3", "f2", ["string"])];
  assert.deepEqual(textLight(hits), { nodes: ["f1", "f2"], tiers: [0, 0] });
  assert.equal(filterText(hits, new Set()).length, 3);
  assert.deepEqual(filterText(hits, new Set(["comment", "string"])).map((h) => h.id), ["s2", "s3"]);
  assert.deepEqual(filterTopic([topic("a", "strong"), topic("b", "likely")], new Set(["likely"])).map((h) => h.file), ["b"]);
  assert.deepEqual(nameLight([{ id: "x" } as never, { id: "x" } as never]), { nodes: ["x"], tiers: [0] });
});

test("a plain word asks the topic table too; paths, dots and phrases do not", () => {
  for (const q of ["database", " api ", "auth"]) assert.ok(isTopicQuery(q), q);
  for (const q of ["ma", "src/main", "a.b", "two words", "foo::bar", "@me"]) assert.ok(!isTopicQuery(q), q);
});

test("the search owns a lit set only while the legend shows its label", () => {
  const label = keptLabel("topic", " database ");
  assert.equal(label, "database (topic)");
  assert.ok(isKept({ label }, label));
  assert.ok(!isKept({ label: "Blast radius: a, 2 levels" }, label));
  assert.ok(!isKept(null, label));
  assert.ok(!isKept({ label }, null));
});

// #521: the list stops above the map corner; counts are matches, not rows.
test("listBottom: above the corner when the box is over it, null when clear of it", () => {
  const corner = { top: 400, left: 12, right: 292 };
  assert.equal(listBottom({ left: 252, width: 520 }, corner, 12), 388);
  assert.equal(listBottom({ left: 304, width: 520 }, corner, 12), null);
  assert.equal(listBottom({ left: 252, width: 520 }, null, 12), null);
  assert.equal(listBottom({ left: 252, width: 520 }, { top: 5, left: 12, right: 292 }, 12), 0);
});

test("counts: the back end's totals, narrowed by chips, never fewer than the hits", () => {
  const text = { hits: [1, 2, 3], total: 30, totalCapped: false, truncated: true };
  assert.deepEqual(textCount(text, 3, false), { n: 30, capped: false });
  assert.deepEqual(textCount(text, 2, true), { n: 2, capped: true });
  assert.deepEqual(answerCount({ hits: [1, 2], total: 0, totalCapped: false }), { n: 2, capped: false });
  const topic = { hits: [1], total: 60, totalCapped: false, counts: { strong: 10, likely: 20, mentioned: 30 } };
  assert.deepEqual(topicCount(topic, new Set(), 1), { n: 60, capped: false });
  // With chips: what is listed, and more when the back end counted more than it sent.
  assert.deepEqual(topicCount(topic, new Set(["strong", "mentioned"] as const), 1), { n: 1, capped: true });
  assert.deepEqual(topicCount(topic, new Set(["strong"] as const), 10), { n: 10, capped: false });
  assert.deepEqual(addCounts({ n: 1, capped: false }, { n: 2, capped: true }), { n: 3, capped: true });
});
