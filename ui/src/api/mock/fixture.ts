// Fixtures for the mock backend, typed by the generated bindings: a change
// to a Rust type breaks this file at compile time. Plain data, no behaviour.

import { sampleColours } from "./fixturePalette.ts";
import type {
  Briefing,
  Envelope,
  FirstOpen,
  IndexStage,
  IndexState,
  LensInfo,
  NodeId,
  NodeRef,
  RecentEntry,
  Snapshot,
  ZoomLevel,
} from "../bindings.ts";
import { EMPTY_SNAPSHOT } from "../../state/reduce.ts";
import { INSPECTOR_NODES, SYMBOL_NODES } from "./overview.ts";
import type { MockSearchOptions } from "./search.ts";
import { BRIEFING_NODES, FIRST_OPEN_UNSEEN, MOCK_BRIEFING, MOCK_BRIEFING_EMPTY, MOCK_BRIEFING_NO_LINKS } from "./briefing.ts";

export interface Scenario {
  /** What `getSnapshot` and `subscribe` return first. */
  snapshot: Snapshot;
  /** Sent after `subscribe`, in order. May hold stale and gapped `seq`. */
  script: Envelope[];
  /** The nodes `select` accepts. */
  nodes: NodeRef[];
  /** Unit names for the Structure legend, and the Size range. */
  lensUnits?: MockUnits;
  /** Units in the city the minimap shows (#134); default 3. Over 24 they are regions. */
  units?: number;
  /** The index failed before the first repository graph was available. */
  firstOpenFailed?: boolean;
  /** The first file imports 22 others (#480), so its Overview has a "Show all". */
  manyImports?: boolean;
  /** How many files `listParseProblems` names (made up, in path order). */
  problems?: number;
  /** The recent repositories the mock starts with (#137); none by default. */
  recent?: RecentEntry[];
  /** A highlight set lit from the start (#348): its label and node ids. */
  highlight?: { label: string; nodes: NodeId[] };
  /** How the mock search answers (#521); the plain mock when left out. */
  search?: MockSearchOptions;
  /** The briefing `getBriefing` answers (#367); none (`notFound`) by default. */
  briefing?: Briefing;
  /** What the user has seen of the first open (#367); already seen by default. */
  firstOpen?: FirstOpen;
}

/** Three recent repositories, one of them no longer on disk (#137). */
export const RECENT: RecentEntry[] = [
  { id: 3, name: "small", displayPath: "~/src/small", exists: true },
  { id: 2, name: "tokio", displayPath: "~/src/tokio", exists: true },
  { id: 1, name: "old-project", displayPath: "~/work/old-project", exists: false },
];

export interface MockUnits {
  names: string[];
  minLines: number;
  maxLines: number;
}

/** Unit names are repository text: one has markup and one is long. */
export const SMALL_UNITS: MockUnits = {
  names: ["core", "<i>ui</i>", "a-very-long-unit-name-from-a-monorepo"],
  minLines: 3,
  maxLines: 2480,
};

/** A repository with more units than the legend shows chips for. */
export const MANY_UNITS: MockUnits = {
  names: Array.from({ length: 12 }, (_, i) => `unit-${i + 1}`),
  minLines: 1,
  maxLines: 90000,
};

/**
 * The lens descriptions as Rust words them (the lens table in
 * crates/atlas-scene/src/lens/defs.rs), with values only when `units` is
 * given. The graph lenses' counts are made up.
 */
export function mockLenses(units: MockUnits | null, connected = true): LensInfo[] {
  // The numbers here are fixtures, not derived; they stand for the real app's.
  // Without the connections the real app counts every file in the first
  // class and has no range above 0 (#564).
  const maxFan = connected ? 14 : 0;
  const files = 120;
  const height = (max: number, unit: string) => (units ? { min: 0, max, unit } : null);
  return [
    {
      id: "structure",
      name: "Structure",
      colourMeans: "Colour shows which unit a file belongs to.",
      heightMeans: "Height shows how many files depend on a file, directly or through others.",
      heightRange: height(connected ? 21 : 0, "files that depend on it"),
      note: null,
      usesConnections: true,
      history: "none",
      scale: units
        ? { kind: "categorical", entries: units.names.map((name) => ({ name })), more: 0 }
        : { kind: "none" },
    },
    {
      id: "size",
      name: "Size",
      colourMeans: "Colour shows lines of code, from the Fewer end of the scale to the More end.",
      heightMeans: "Height shows lines of code.",
      heightRange: units ? { min: units.minLines, max: units.maxLines, unit: "lines" } : null,
      note: null,
      usesConnections: false,
      history: "none",
      scale: units
        ? { kind: "sequential", min: units.minLines, max: units.maxLines, unit: "lines" }
        : { kind: "none" },
    },
    {
      id: "dependencies",
      name: "Dependencies",
      colourMeans: "Colour shows how many files a file depends on, from few to many.",
      heightMeans: "Height shows how many files depend on a file.",
      heightRange: height(connected ? 21 : 0, "files that depend on it"),
      note: null,
      usesConnections: true,
      history: "none",
      scale: units ? { kind: "twoHue", min: 0, max: maxFan, unit: "files it depends on" } : { kind: "none" },
    },
    {
      id: "cycles",
      name: "Cycles",
      colourMeans: "Colour shows whether a file is part of a dependency cycle.",
      heightMeans: "Height shows how many files are in its cycle.",
      heightRange: height(connected ? 5 : 0, "files in the cycle"),
      note: null,
      usesConnections: true,
      history: "none",
      scale: units
        ? {
            kind: "classes",
            classes: [
              { name: "Not in a cycle", colour: null, files: connected ? files - 8 : files },
              { name: "In a cycle", colour: sampleColours.vermilion, files: connected ? 8 : 0 },
            ],
          }
        : { kind: "none" },
    },
    {
      id: "unused",
      name: "Unused",
      colourMeans: "Colour shows how sure Atlas is that nothing uses a file.",
      heightMeans: "Height shows the lines that could be removed.",
      heightRange: height(connected ? 640 : 0, "lines that could be removed"),
      note: "Provisional until entry points exist (M3).",
      usesConnections: true,
      history: "none",
      scale: units
        ? {
            kind: "classes",
            classes: [
              { name: "In use", colour: null, files: connected ? 109 : files },
              { name: "Possibly unused", colour: sampleColours.peach, files: connected ? 7 : 0 },
              { name: "Unused", colour: sampleColours.vermilion, files: connected ? 4 : 0 },
            ],
          }
        : { kind: "none" },
    },
    ...mockGitLenses(units != null),
    {
      id: "complexity",
      name: "Complexity",
      colourMeans: "Colour shows the cyclomatic complexity of a file, from low to high.",
      heightMeans: "Height shows the complexity of the most complex function in the file.",
      note: "Counted for the languages Atlas reads functions in; others show zero.",
      usesConnections: false,
      history: "none",
      scale: units ? { kind: "twoHue", min: 1, max: 48, unit: "complexity" } : { kind: "none" },
    },
    {
      id: "language",
      name: "Language",
      colourMeans: "Colour shows the programming language of a file.",
      heightMeans: "Height shows lines of code.",
      note: null,
      usesConnections: false,
      history: "none",
      scale: units
        ? {
            kind: "classes",
            classes: [
              { name: "Rust", colour: sampleColours.orange, files: 70 },
              { name: "Python", colour: sampleColours.blue, files: 30 },
              { name: "TypeScript", colour: sampleColours.sky, files: 12 },
              { name: "Other", colour: null, files: 8 },
            ],
          }
        : { kind: "none" },
    },
    {
      id: "publicApi",
      name: "Public API",
      colourMeans: "Colour shows whether a file exports symbols others can use.",
      heightMeans: "Height shows how many symbols a file exports.",
      note: "Counts exported symbols, members included; what counts as exported depends on the language.",
      usesConnections: false,
      history: "none",
      scale: units
        ? {
            kind: "classes",
            classes: [
              { name: "Internal", colour: null, files: 84 },
              { name: "Exports symbols", colour: sampleColours.blue, files: 36 },
            ],
          }
        : { kind: "none" },
    },
    {
      id: "custom",
      name: "Custom",
      colourMeans: "Colour shows the value your file gives a file, from low to high.",
      heightMeans: "Height shows the height your file gives a file, or its value when there is no height column.",
      note: 'No file loaded. Type "custom lens" in the search box to load a CSV or JSON file.',
      usesConnections: false,
      history: "none",
      scale: units ? { kind: "sequential", min: 0, max: 100, unit: "your units" } : { kind: "none" },
    },
  ];
}

/**
 * The Git lenses (#558) as Rust words them. Owners names invented authors
 * only (personal data: docs/plan/m2-interface.md); the counts are made up.
 */
export function mockGitLenses(values: boolean): LensInfo[] {
  const blameNote = "Uses every line as it is now; the time window does not apply.";
  return [
    {
      id: "churn",
      name: "Churn",
      colourMeans: "Colour shows how many commits changed a file in the time window.",
      heightMeans: "Height shows the lines added and removed in the time window.",
      note: "The time window counts back from today.",
      usesConnections: false,
      history: "window",
      scale: values ? { kind: "sequential", min: 0, max: 23, unit: "commits" } : { kind: "none" },
    },
    {
      id: "age",
      name: "Age",
      colourMeans: "Colour shows the days since a file last changed.",
      heightMeans: "Height shows the days since a file was added.",
      note: "Days are counted back from today.",
      usesConnections: false,
      history: "commits",
      scale: values
        ? { kind: "sequential", min: 2, max: 1460, unit: "days since the last change" }
        : { kind: "none" },
    },
    {
      id: "owners",
      name: "Owners",
      colourMeans: "Colour shows the person with the most lines in a file, by blame.",
      heightMeans: "Height shows how many people have changed a file.",
      note: blameNote,
      usesConnections: false,
      history: "blame",
      scale: values
        ? {
            kind: "classes",
            classes: [
              { name: "Author A", colour: sampleColours.orange, files: 61 },
              { name: "Author B", colour: sampleColours.sky, files: 37 },
              { name: "Author C", colour: sampleColours.green, files: 15 },
              { name: "Others", colour: null, files: 5 },
              { name: "Not blamed", colour: "#5A6270", files: 2 },
            ],
          }
        : { kind: "none" },
    },
    {
      id: "knowledgeRisk",
      name: "Knowledge risk",
      colourMeans:
        "Colour shows the share of a file's lines written by one person, from shared to one person.",
      heightMeans: "Height shows the lines at risk if that person leaves.",
      note: blameNote,
      usesConnections: false,
      history: "blame",
      scale: values ? { kind: "twoHue", min: 22, max: 100, unit: "% of lines by one person" } : { kind: "none" },
    },
  ];
}

/** The i-th made-up file with a parse problem (ids start at 0x1000). */
export function problemNode(i: number): NodeRef {
  const path = `src/mod${String(i % 97).padStart(2, "0")}/file-${String(i).padStart(5, "0")}.rs`;
  return {
    id: (0x1000 + i).toString(16).padStart(16, "0"),
    kind: "file",
    name: `file-${String(i).padStart(5, "0")}.rs`,
    path,
  };
}

/** The made-up file a problem row's id names, if it is one. */
export function problemNodeOf(id: string): NodeRef | undefined {
  const i = Number.parseInt(id, 16) - 0x1000;
  return /^[0-9a-f]{16}$/.test(id) && i >= 0 && i < 1_000_000 ? problemNode(i) : undefined;
}

/** A project of under 30 files opens at Files: Systems and Modules are skipped (SDD 4.2). */
export const SMALL_LEVELS: ZoomLevel[] = ["files", "symbols", "code"];

const repo = (name: string, git: "none" | "shallow" | "full" = "full") => ({
  name,
  branch: git === "none" ? null : "main",
  rootLabel: `~/src/${name}`,
  levels: SMALL_LEVELS,
  git,
});

const file = (n: number, name: string, path: string): NodeRef => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "file",
  name,
  path,
});

/** The small mock repository's one unit and module (#129: the mock's location). */
export const SMALL_UNIT: NodeRef = { id: "0000000000000010", kind: "unit", name: "small", path: null };
export const SMALL_MODULE: NodeRef = { id: "0000000000000020", kind: "module", name: "src", path: "src" };

/** The small mock repository's files. Names are repository text. */
export const SMALL_NODES: NodeRef[] = [
  file(1, "main.rs", "src/main.rs"),
  file(2, "lib.rs", "src/lib.rs"),
  file(3, "<b>not bold</b>.rs", "src/<b>not bold</b>.rs"),
];

/** Index state at the start of a run. */
export const INDEXING: IndexState = {
  phase: "indexing",
  stage: "walk",
  done: 0,
  total: null,
  parseProblems: 0,
  error: null,
};

const indexing = (stage: IndexStage, done: number, total: number | null): Envelope["event"] => ({
  type: "indexChanged",
  index: { ...INDEXING, stage, done, total },
});

/**
 * The search scenario's files (#521): a workspace of eight crates, each with
 * source folders and a tests folder, and a few configuration files, about
 * 3,100 files in all, so a topic has groups of realistic size (over a
 * thousand Strong for Tests). Invented names; repository text.
 */
export const SEARCH_NODES: NodeRef[] = (() => {
  const crates = ["core", "walk", "printer", "matcher", "searcher", "store", "cli", "glob"];
  const modules = ["walk", "parse", "query", "cache", "error", "config", "log", "search", "store", "db",
    "flags", "args", "print", "color", "line", "buffer", "path", "glob", "sink", "stats"];
  const folders = ["", "util", "impl", "io", "fmt", "text", "sys", "api", "model", "types", "engine"];
  const kinds = ["test", "tests", "spec", "regression", "it", "matched", "fixtures", "cases", "misc", "binary"];
  const paths: string[] = ["Cargo.toml", ".cargo/config.toml", ".github/workflows/ci.yml", "README.md", "tests/util.rs"];
  for (const c of crates) {
    for (const f of folders) for (const m of modules) paths.push(`crates/${c}/src/${f === "" ? "" : `${f}/`}${m}.rs`);
    for (const m of modules) for (const k of kinds) paths.push(`crates/${c}/tests/${m}_${k}.rs`);
  }
  return paths.map((p, i) => file(0x1000 + i, p.split("/").pop()!, p));
})();

/** The highlight scenario's files (#348): 18 files over the 3 mock districts. */
export const HIGHLIGHT_NODES: NodeRef[] = Array.from({ length: 18 }, (_, i) =>
  file(0x40 + i, `store${i + 1}.rs`, `src/db/store${i + 1}.rs`),
);

/**
 * The links-many scenario's files (#480): the small repository's three and 24
 * more, so the first file has 22 imports and its Overview needs "Show all".
 */
export const LINKS_NODES: NodeRef[] = [
  ...SMALL_NODES,
  ...Array.from({ length: 24 }, (_, i) => file(0x70 + i, `part${i + 1}.rs`, `src/part${i + 1}.rs`)),
];

const symbolNode = (n: number, name: string, path: string): NodeRef => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "symbol",
  name,
  path,
});

/**
 * The links-many scenario's unused symbols (#549): 22 that are unused and 30
 * that only a Possible connection points at, with qualified names as the real
 * index gives them, so `select` can resolve every row of the Unused tool.
 */
export const UNUSED_SYMBOLS: NodeRef[] = [
  ...Array.from({ length: 22 }, (_, i) => symbolNode(0x200 + i, `util::helper_${i + 1}`, "src/lib.rs")),
  ...Array.from({ length: 30 }, (_, i) => symbolNode(0x240 + i, `util::maybe_${i + 1}`, "src/part1.rs")),
];

/** Folders for the Cycles tool's folder rings (#549), with full paths. */
export const FOLDER_NODES: NodeRef[] = [
  "crates/core/src/graph",
  "crates/core/src/index",
  "crates/core/src/query",
  "crates/app/src/api",
  "crates/app/src/repo",
  "crates/web/src/state",
  "crates/web/src/tools",
].map((path, i) => ({ id: (0x300 + i).toString(16).padStart(16, "0"), kind: "module", name: path.split("/").pop()!, path }));

export const scenarios: Record<string, Scenario> = {
  // The inspector's cases (#138): a file with a class and methods, one with
  // 5,000 symbols, an asset, a file with a parse problem, and symbols.
  inspector: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: { name: "small", branch: "main", rootLabel: "~/src/small", levels: SMALL_LEVELS, git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 6 },
    },
    script: [],
    nodes: [...SMALL_NODES, ...INSPECTOR_NODES],
  },
  small: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      location: { level: "files" },
      repo: { name: "small", branch: "main", rootLabel: "~/src/small", levels: SMALL_LEVELS, git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
    },
    script: [
      // Already in the snapshot: the client must drop it.
      { seq: 4, event: { type: "hello", seq: 4 } },
      { seq: 6, event: { type: "hello", seq: 5 } },
      { seq: 7, event: { type: "lensChanged", lens: "size" } },
    ],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // A repository opening (#125): the index state names each stage and a
  // count, ends ready, and a rebuild fails with the log path.
  indexing: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: { name: "small", branch: "main", rootLabel: "~/src/small", levels: SMALL_LEVELS, git: "full" },
      index: { ...INDEXING },
    },
    script: [
      { seq: 3, event: indexing("walk", 120, 120) },
      { seq: 4, event: indexing("place", 0, null) },
      { seq: 5, event: indexing("parse", 60, 120) },
      { seq: 6, event: indexing("parse", 120, 120) },
      {
        seq: 7,
        event: {
          type: "indexChanged",
          index: { ...INDEXING, phase: "ready", stage: null, done: 3, parseProblems: 2 },
        },
      },
    ],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // A project with 30 units: the minimap shows regions (#134).
  big: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: repo("big"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 30 },
    },
    script: [],
    // Thirty files or more: the project opens at the Systems level.
    nodes: Array.from({ length: 30 }, (_, i) => file(i + 1, `file${i + 1}.rs`, `src/file${i + 1}.rs`)),
    units: 30,
  },
  // Connections being followed after a change on disk, then current with
  // their measures again (#422).
  links: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      links: { phase: "updating", measuresCurrent: false, generation: 3, nodes: [], more: false },
    },
    script: [],
    nodes: [...SMALL_NODES, SMALL_UNIT, SMALL_MODULE, ...SYMBOL_NODES],
    lensUnits: SMALL_UNITS,
  },
  // Connections found and measured: the graph lenses have current values
  // (#444).
  lenses: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // The links scenario with 27 files, so the first file has 22 imports and
  // its Overview needs "Show all" (#480).
  "links-many": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 27 },
      links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false },
    },
    script: [],
    nodes: [...LINKS_NODES, SMALL_UNIT, SMALL_MODULE, ...SYMBOL_NODES, ...UNUSED_SYMBOLS, ...FOLDER_NODES],
    manyImports: true,
    lensUnits: SMALL_UNITS,
  },
  // The git history being read after the city is shown (#443): blame under
  // way. No author appears anywhere: the state holds counts only.
  history: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      history: {
        phase: "blaming",
        commits: 250,
        blameDone: 30,
        blameTotal: 90,
        complete: true,
        oldestTime: 1_600_000_000,
        generation: 1,
      },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // A shallow clone whose history is read: it goes back to 14 November 2023
  // (SDD 17.3).
  "history-short": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small", "shallow"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      history: {
        phase: "ready",
        commits: 250,
        blameDone: 90,
        blameTotal: 90,
        complete: false,
        oldestTime: 1_700_000_000,
        generation: 2,
      },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // A SCIP index in use (#457): most documents used, one file changed since.
  scip: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      links: {
        phase: "ready",
        measuresCurrent: true,
        generation: 3,
        nodes: [],
        more: false,
        scip: { phase: "used", file: "index.scip", documents: 40, used: 38, empty: 1, stale: 2, reason: null, replaced: 1 },
      },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
  // The index states of SDD 17.3 that have a screen (#136).
  updating: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "updating", done: 3 },
    },
    script: [],
    nodes: SMALL_NODES,
  },
  problems: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3, parseProblems: 5 },
    },
    script: [],
    nodes: SMALL_NODES,
    problems: 5,
  },
  // A list long enough to need windowing.
  "problems-many": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("big"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3, parseProblems: 50_000 },
    },
    script: [],
    nodes: SMALL_NODES,
    problems: 50_000,
  },
  error: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: {
        ...EMPTY_SNAPSHOT.index,
        phase: "error",
        error: {
          message: "the index could not be written: the cache folder is read-only",
          logPath: "~/.cache/atlas/logs/index.log",
        },
      },
    },
    script: [],
    nodes: SMALL_NODES,
    // A first open that fails builds no city (crates/atlas-app/src/repo/tests.rs,
    // a_first_open_that_fails_reports_an_error): the minimap is empty (#520).
    units: 0,
    firstOpenFailed: true,
  },
  nogit: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("plain", "none"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
    },
    script: [],
    nodes: SMALL_NODES,
  },
  lowpower: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      lowPower: true,
    },
    script: [],
    nodes: SMALL_NODES,
  },
  // A search result lit on the map (#348): a dozen files over three
  // districts, and one id that is not on the map.
  highlight: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 18 },
    },
    script: [],
    nodes: HIGHLIGHT_NODES,
    lensUnits: SMALL_UNITS,
    highlight: {
      label: "Search: database (topic)",
      nodes: [...HIGHLIGHT_NODES.slice(0, 12).map((n) => n.id), "00000000000fffff"],
    },
  },
  // First open (#367): a repository of two districts opened for the first
  // time, with its briefing and tour, in the default (first) view.
  briefing: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      location: { level: "files" },
      repo: { name: "notes", branch: "main", rootLabel: "~/src/notes", levels: ["systems", "modules", "files", "symbols", "code"], git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 6 },
      links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false },
    },
    script: [],
    nodes: BRIEFING_NODES,
    units: 2,
    lensUnits: { names: ["app", "core"], minLines: 4, maxLines: 310 },
    briefing: MOCK_BRIEFING,
    firstOpen: FIRST_OPEN_UNSEEN,
  },
  // The same repository with its connections not found (#578): the rows and
  // stops that need them say so.
  "briefing-nolinks": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      location: { level: "files" },
      repo: { name: "notes", branch: "main", rootLabel: "~/src/notes", levels: ["systems", "modules", "files", "symbols", "code"], git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 6 },
    },
    script: [],
    nodes: BRIEFING_NODES,
    units: 2,
    lensUnits: { names: ["app", "core"], minLines: 4, maxLines: 310 },
    briefing: MOCK_BRIEFING_NO_LINKS,
    firstOpen: FIRST_OPEN_UNSEEN,
  },
  // A repository with no files: a briefing with no stops, so no tour (#578).
  "briefing-empty": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      location: { level: "files" },
      // A git repository with no files yet: the legend has no units to name (#609).
      repo: { name: "blank", branch: "main", rootLabel: "~/src/blank", levels: ["systems", "modules", "files", "symbols", "code"], git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 0 },
      links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false },
    },
    script: [],
    nodes: [],
    units: 0,
    lensUnits: { names: [], minLines: 0, maxLines: 0 },
    briefing: MOCK_BRIEFING_EMPTY,
    firstOpen: FIRST_OPEN_UNSEEN,
  },
  // No repository is open: like Rust, everything works but `select`.
  empty: { snapshot: { ...EMPTY_SNAPSHOT }, script: [], nodes: [], lensUnits: SMALL_UNITS },
  // First launch with a recent list (#137).
  first: { snapshot: { ...EMPTY_SNAPSHOT }, script: [], nodes: [], recent: RECENT },
  // A repository with no files (SDD 21, #137): the drop target stays.
  emptyrepo: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      repo: repo("blank"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 0 },
    },
    script: [],
    nodes: [],
    // No files, so no districts in the minimap, the legend or the Overview.
    units: 0,
    lensUnits: { names: [], minLines: 0, maxLines: 0 },
    recent: RECENT,
  },
  // A jump in `seq`, to see the gap report.
  gap: {
    snapshot: { ...EMPTY_SNAPSHOT, seq: 1 },
    script: [
      { seq: 2, event: { type: "hello", seq: 1 } },
      { seq: 9, event: { type: "hello", seq: 1 } },
    ],
    nodes: [],
    lensUnits: SMALL_UNITS,
  },
  // More units than the legend has chips for.
  many: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: { name: "many", branch: "main", rootLabel: "~/src/many", levels: SMALL_LEVELS, git: "full" },
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: MANY_UNITS,
  },
  // Search results shaped like the real back end's (#521): symbols in every
  // file, a slow topic answer (the waiting line shows), and big groups.
  search: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: repo("search"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: SEARCH_NODES.length },
    },
    script: [],
    nodes: SEARCH_NODES,
    units: 8,
    search: { generatedSymbols: true, topicPauseMs: 500 },
  },
  // The same before its full-text table is built (#521): `text:` says so.
  "text-not-ready": {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 5,
      repo: repo("search"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: SEARCH_NODES.length },
    },
    script: [],
    nodes: SEARCH_NODES,
    units: 8,
    search: { generatedSymbols: true, topicPauseMs: 500, textIndex: false },
  },
  // Connections measured and current (#492): the empty search box lists
  // Landmarks.
  linksMeasured: {
    snapshot: {
      ...EMPTY_SNAPSHOT,
      seq: 2,
      location: { level: "files" },
      repo: repo("small"),
      index: { ...EMPTY_SNAPSHOT.index, phase: "ready", done: 3 },
      links: { phase: "ready", measuresCurrent: true, generation: 3, nodes: [], more: false },
    },
    script: [],
    nodes: SMALL_NODES,
    lensUnits: SMALL_UNITS,
  },
};
