// The mock search commands (#424), as crates/atlas-app/src/repo/search.rs
// answers them: names at once, text and topics after a pause; a newer
// request of a kind makes the older one answer `cancelled`. The names,
// lines and reasons are invented; names are repository text.
//
// Shaped like the real answers (#521, compared with the search_text and
// search_topic examples on a fetched test repository): each line of a file
// belongs to the file or to one symbol, never both; a text hit lists up to
// three of its lines and the kinds of text they hold; a known topic has a
// title and Strong, Likely and Mentioned matches with reasons, several
// without a line; a plain word is not a topic and finds Likely and
// Mentioned matches only, a word nothing uses finds nothing; counts cover
// every match while at most the cap is sent.

import { ApiFailure } from "../backend.ts";
import { mockText } from "./files.ts";
import type {
  NameAnswer,
  NameHit,
  NodeRef,
  TextAnswer,
  TextHit,
  Strength,
  TextColumn,
  TopicAnswer,
  TopicHit,
  TopicReason,
} from "../bindings.ts";

/** As `atlas_api::search::SEARCH_PAUSE_MS`. */
export const SEARCH_PAUSE_MS = 150;
/** As `MAX_NAME_HITS`, `MAX_TEXT_HITS` and `MAX_TOPIC_HITS`. */
export const MAX_HITS = { names: 50, text: 50, topic: 100 } as const;

/** Invented symbols of a mock file, by file name. */
const SYMBOLS: Record<string, string[]> = {
  "main.rs": ["main", "Config::load", "run_server"],
  "lib.rs": ["Counter", "Counter::bump", "parse_args"],
};

/** As `MAX_TEXT_LINES` and `MAX_REASONS`. */
export const MAX_TEXT_LINES = 3;
export const MAX_REASONS = 3;
/** As `NO_TEXT_INDEX`. */
export const NO_TEXT_INDEX = "no text index: words in code, comments and strings are not searched";

/** Search behaviour of a mock scenario (#521). */
export interface MockSearchOptions {
  /** Every file gets symbols made from its name (the default: only `main.rs` and `lib.rs` have some). */
  generatedSymbols?: boolean;
  /** The topic answer's pause, ms; the text pause otherwise. */
  topicPauseMs?: number;
  /** False: the index has no full-text table yet. */
  textIndex?: boolean;
}

/** As `MAX_COUNTED`: name and text matches are counted up to this many. */
export const MAX_COUNTED = 200;

const counted = (n: number) => ({ total: Math.min(n, MAX_COUNTED), totalCapped: n > MAX_COUNTED });

export interface MockSearch {
  searchNames(query: string, limit: number): Promise<NameAnswer>;
  searchText(query: string, limit: number): Promise<TextAnswer>;
  searchTopic(query: string, limit: number): Promise<TopicAnswer>;
}

/** UTF-16 offsets in `text` of a case-folded subsequence match of `q`, or null. */
export function subsequence(q: string, text: string): number[] | null {
  const want = q.toLowerCase();
  const hay = text.toLowerCase();
  const at: number[] = [];
  let j = 0;
  for (let i = 0; i < hay.length && j < want.length; i++) {
    if (hay[i] === want[j]) {
      at.push(i);
      j++;
    }
  }
  return j === want.length ? at : null;
}

interface Entry {
  id: string;
  kind: "file" | "symbol";
  name: string;
  qualified: string;
  path: string;
  /** The file holding it (itself for a file). */
  file: string;
  rank: number;
}

const stemOf = (name: string) => name.replace(/\.[^.]*$/, "");
const pascal = (w: string) => w.split(/[_\-.]/).filter(Boolean).map((p) => p[0].toUpperCase() + p.slice(1)).join("");

/** Symbols made from a file's name (#521), for scenarios that ask for them. */
export function generatedSymbols(fileName: string, path: string): string[] {
  // Configuration and text files have no symbols.
  if (!/\.(rs|py|ts|tsx|js)$/.test(fileName)) return [];
  const stem = stemOf(fileName).replace(/[^A-Za-z0-9_]/g, "_");
  if (stem === "") return [];
  if (/(^|\/)tests?\//.test(path) || /test|spec/.test(stem)) return [`test_${stem}`, `${stem}_cases`, `assert_${stem}`];
  const type = pascal(stem);
  return [type, `${type}::new`, `${type}::run`, `${stem}_lines`];
}

function entries(nodes: NodeRef[], generated = false): Entry[] {
  const out: Entry[] = [];
  nodes.forEach((n, i) => {
    if (n.kind !== "file") return;
    const path = n.path ?? n.name;
    const rank = nodes.length - i;
    out.push({ id: n.id, kind: "file", name: n.name, qualified: path, path, file: n.id, rank });
    (SYMBOLS[n.name] ?? (generated ? generatedSymbols(n.name, path) : [])).forEach((q, k) => {
      const short = q.split("::").pop() ?? q;
      const id = (BigInt(`0x${n.id}`) * 16n + BigInt(k + 1) + (1n << 60n)).toString(16).padStart(16, "0");
      out.push({ id, kind: "symbol", name: short, qualified: q, path, file: n.id, rank });
    });
  });
  return out;
}

/**
 * The symbol a search hit names, and its file (#466: the search box selects,
 * flies to and previews symbols). Undefined for any other id.
 */
export function searchSymbolOf(
  nodes: NodeRef[],
  id: string,
  generated = false,
): { symbol: NodeRef; file: NodeRef; line: number } | undefined {
  if (!/^[0-9a-f]{1,16}$/i.test(id)) return undefined;
  // Symbol ids carry their file's id: look in that file alone.
  const fileId = (BigInt(`0x${id}`) & ((1n << 60n) - 1n)) >> 4n;
  const owner = nodes.filter((n) => n.kind === "file" && BigInt(`0x${n.id}`) === fileId);
  const e = entries(owner, generated).find((x) => x.kind === "symbol" && x.id === id);
  const file = e && nodes.find((n) => n.id === e.file);
  if (!e || !file) return undefined;
  // The line it starts on, inside the file the Code tab shows (#601).
  const line = fittedLines(e, nodes, generated, new Map())[0]?.line ?? 1;
  return { symbol: { id: e.id, kind: "symbol", name: e.qualified, path: e.path }, file, line };
}

/** As Rust: `noRepository` with none open, `notFound` until the first index is ready. */
const notReady = (hasRepo: boolean, indexReady: boolean) =>
  !hasRepo
    ? new ApiFailure({ code: "noRepository", message: "mock: no repository is open" })
    : !indexReady
      ? new ApiFailure({ code: "notFound", message: "mock: the index is not ready" })
      : null;

export function createMockSearch(
  nodes: () => NodeRef[],
  hasRepo: () => boolean,
  pauseMs: number = SEARCH_PAUSE_MS,
  indexReady: () => boolean = () => true,
  options: MockSearchOptions = {},
): MockSearch {
  const lanes = { names: 0, text: 0, topic: 0 };
  const pause = (lane: "text" | "topic", ticket: number) =>
    new Promise<boolean>((done) =>
      setTimeout(() => done(lanes[lane] === ticket), lane === "topic" ? (options.topicPauseMs ?? pauseMs) : pauseMs),
    );
  const textIndex = options.textIndex !== false;
  const all = () => entries(nodes(), options.generatedSymbols === true);
  const fitted = (e: Entry, counts: Map<string, number>) => fittedLines(e, nodes(), options.generatedSymbols === true, counts);

  return {
    async searchNames(query, limit) {
      lanes.names += 1;
      const failure = notReady(hasRepo(), indexReady());
      if (failure) throw failure;
      const q = query.trim();
      const max = Math.max(1, Math.min(limit, MAX_HITS.names));
      const byPath = q.includes("/");
      const qualified = !byPath && (q.includes("::") || q.includes("."));
      const found: NameHit[] = [];
      for (const e of all()) {
        if (byPath && e.kind !== "file") continue;
        const text = byPath ? e.path : qualified && e.kind === "symbol" ? e.qualified : e.name;
        const matched = subsequence(q, text);
        if (!matched) continue;
        const lower = text.toLowerCase();
        const tier = q === "" ? "other" : lower === q.toLowerCase() ? "exact" : lower.startsWith(q.toLowerCase()) ? "prefix" : "other";
        found.push({
          id: e.id,
          kind: e.kind,
          text,
          field: byPath ? "path" : qualified && e.kind === "symbol" ? "qualified" : "name",
          tier,
          matched,
          path: e.path,
          rank: e.rank,
        });
      }
      const order = ["exact", "prefix", "wordStart", "other"];
      found.sort((a, b) => order.indexOf(a.tier) - order.indexOf(b.tier) || (b.rank ?? 0) - (a.rank ?? 0) || a.text.localeCompare(b.text));
      return { query, hits: found.slice(0, max), cancelled: false, truncated: found.length > max, ...counted(found.length), ms: 0.1 };
    },

    async searchText(query, limit) {
      const ticket = ++lanes.text;
      const failure = notReady(hasRepo(), indexReady());
      if (failure) throw failure;
      if (!(await pause("text", ticket))) {
        return { query, hits: [], cancelled: true, truncated: false, total: 0, totalCapped: false, notes: [], ms: 0 };
      }
      if (!textIndex) {
        return { query, hits: [], cancelled: false, truncated: false, total: 0, totalCapped: false, notes: [NO_TEXT_INDEX], ms: 1 };
      }
      const words = textWords(query);
      const found: { hit: TextHit; score: number; rank: number }[] = [];
      if (words.length > 0) {
        const counts = new Map<string, number>();
        for (const e of all()) {
          const lines = fitted(e, counts);
          const text = lines.map((l) => l.text.toLowerCase()).join("\n");
          if (!words.every((w) => text.includes(w))) continue;
          const matched = lines.filter((l) => words.some((w) => l.text.toLowerCase().includes(w)));
          const columns = COLUMN_ORDER.filter((c) => matched.some((l) => l.column === c));
          found.push({
            hit: {
              id: e.id,
              kind: e.kind,
              name: e.kind === "file" ? e.name : e.qualified,
              path: e.path,
              file: e.file,
              columns,
              lines: matched.slice(0, MAX_TEXT_LINES).map((l) => ({ line: l.line, text: l.text })),
              // Every matching line, as the back end counts them; the row says "N more lines".
              matchingLines: matched.length,
            },
            score: matched.length + (e.kind === "symbol" ? 0.5 : 0),
            rank: e.rank,
          });
        }
      }
      found.sort((a, b) => b.score - a.score || b.rank - a.rank || a.hit.path.localeCompare(b.hit.path));
      const max = Math.max(1, Math.min(limit, MAX_HITS.text));
      const hits = found.slice(0, max).map((f) => f.hit);
      return { query, hits, cancelled: false, truncated: found.length > max, ...counted(found.length), notes: [], ms: 2 };
    },

    async searchTopic(query, limit) {
      const ticket = ++lanes.topic;
      const failure = notReady(hasRepo(), indexReady());
      if (failure) throw failure;
      if (!(await pause("topic", ticket))) {
        return {
          query,
          topic: null,
          hits: [],
          counts: { strong: 0, likely: 0, mentioned: 0 },
          cancelled: true,
          truncated: false,
          total: 0,
          totalCapped: false,
          notes: [],
          ms: 0,
        };
      }
      const word = query.trim().toLowerCase();
      const topic = findTopic(word);
      const words = topic ? topic.words : word.split(/\s+/).filter((w) => w.length >= 2);
      const byFile = new Map<string, Entry[]>();
      for (const e of all()) {
        const list = byFile.get(e.file);
        if (list) list.push(e);
        else byFile.set(e.file, [e]);
      }
      const matches: { hit: TopicHit; score: number }[] = [];
      for (const [file, list] of byFile) {
        const reasons = reasonsFor(list, words, topic, textIndex);
        if (reasons.length === 0) continue;
        reasons.sort((a, b) => ORDER[a.strength] - ORDER[b.strength] || b.count - a.count);
        const strength = reasons[0].strength;
        const score = reasons.reduce((n, r) => n + WEIGHT[r.strength] * Math.min(r.count, 5), 0);
        matches.push({
          hit: { file, path: list[0].path, strength, reasons: reasons.slice(0, MAX_REASONS), moreReasons: Math.max(0, reasons.length - MAX_REASONS) },
          score,
        });
      }
      matches.sort((a, b) => ORDER[a.hit.strength] - ORDER[b.hit.strength] || b.score - a.score || a.hit.path.localeCompare(b.hit.path));
      const count = (s: Strength) => matches.filter((m) => m.hit.strength === s).length;
      const max = Math.max(1, Math.min(limit, MAX_HITS.topic));
      return {
        query,
        topic: topic?.title ?? null,
        hits: matches.slice(0, max).map((m) => m.hit),
        counts: { strong: count("strong"), likely: count("likely"), mentioned: count("mentioned") },
        cancelled: false,
        truncated: matches.length > max,
        total: matches.length,
        totalCapped: false,
        notes: textIndex ? [] : [NO_TEXT_INDEX],
        ms: 30,
      };
    },
  };
}

const COLUMN_ORDER: readonly TextColumn[] = ["ident", "comment", "string"];
/** Parts a mock file uses from elsewhere. */
const USED = ["walker", "buffer", "sink", "printer", "matcher", "cache"];

/** A line of a mock file: its number, text and kind; it belongs to one file or symbol. */
interface MockLine {
  line: number;
  text: string;
  column: TextColumn;
}

/** The lines of an entry: a file's own lines are outside its symbols. */
function linesOf(e: Entry): MockLine[] {
  const stem = stemOf(e.path.split("/").pop() ?? e.name);
  if (e.kind === "file") {
    // Each file uses one of a few others' parts, so a plain word is mentioned in files not named for it.
    const other = USED[[...e.path].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7) % USED.length];
    return [
      { line: 1, text: `//! ${stem}: reads the ${stem} config and logs each error`, column: "comment" },
      { line: 3, text: `use crate::${stem}::Options;`, column: "ident" },
      { line: 4, text: `use crate::${other}::${pascal(other)};`, column: "ident" },
    ];
  }
  // Symbols of a file are 30 lines apart, in the order the mock lists them.
  const k = Number(BigInt(`0x${e.id}`) & 0xfn) - 1;
  const at = 10 + 30 * Math.max(0, k);
  const short = e.name;
  if (/^(test_|assert_)|_cases$/.test(short)) {
    return [
      { line: at, text: `fn ${short}() {`, column: "ident" },
      { line: at + 2, text: `// ${short}: expect the ${stem} test output`, column: "comment" },
      { line: at + 3, text: `assert_eq!(${stem}::run(), expected);`, column: "ident" },
      { line: at + 5, text: `let name = "${stem} test";`, column: "string" },
    ];
  }
  return [
    { line: at, text: `pub fn ${short}(config: &Config) -> Result<()> {`, column: "ident" },
    { line: at + 2, text: `// ${short}: search the ${stem} lines, then log them`, column: "comment" },
    { line: at + 4, text: `let msg = "${short} failed: no ${stem} found";`, column: "string" },
    { line: at + 6, text: `${e.qualified.replace(/::/g, "_").toLowerCase()}_inner(config)?;`, column: "ident" },
  ];
}

/**
 * The text of a file in a scenario with generated symbols (#521, #601): every
 * line the text search names sits at its number, the others are blank, so a
 * hit opens on the line it quotes. `null` in other scenarios.
 */
export function searchFileText(nodes: NodeRef[], file: NodeRef, options: MockSearchOptions | undefined): string | null {
  if (options?.generatedSymbols !== true || file.kind !== "file") return null;
  const lines = entries(nodes.filter((n) => n.id === file.id), true).flatMap(linesOf);
  if (lines.length === 0) return null;
  const out = Array.from({ length: Math.max(...lines.map((l) => l.line)) }, () => "");
  for (const l of lines) out[l.line - 1] = l.text;
  return `${out.join("\n")}\n`;
}

/**
 * An entry's lines, kept inside its file as the Code tab shows it (#601): in a
 * scenario without generated symbols the mock file is short, so a line past
 * its end moves to the last line, and two lines on one number become one.
 */
function fittedLines(e: Entry, nodes: NodeRef[], generated: boolean, counts: Map<string, number>): MockLine[] {
  const lines = linesOf(e);
  if (generated) return lines;
  let count = counts.get(e.file);
  if (count === undefined) {
    const f = nodes.find((n) => n.id === e.file);
    count = f ? Math.max(1, mockText(f).split("\n").length - 1) : 1;
    counts.set(e.file, count);
  }
  const seen = new Set<number>();
  const out: MockLine[] = [];
  for (const l of lines) {
    const line = Math.min(l.line, count);
    if (seen.has(line)) continue;
    seen.add(line);
    out.push({ ...l, line });
  }
  return out;
}

/** The words of a text query, lowercased, quotes dropped, a trailing `*` dropped. */
function textWords(query: string): string[] {
  return query
    .toLowerCase()
    .replaceAll('"', " ")
    .split(/\s+/)
    .map((w) => w.replace(/\*$/, ""))
    .filter((w) => w !== "");
}

interface MockTopic {
  title: string;
  names: readonly string[];
  words: readonly string[];
  /** Strong evidence from the path alone, e.g. "test file", "folder tests/". */
  kinds: (path: string) => string[];
}

const folder = (path: string, names: readonly string[]) => {
  const parts = path.split("/").slice(0, -1);
  const hit = parts.find((p) => names.includes(p));
  return hit ? [`folder ${hit}/`] : [];
};

/** A few real topics, by title (as `atlas-graph`'s topic table names them), with their aliases. */
const TOPICS: readonly MockTopic[] = [
  {
    title: "Tests",
    names: ["tests", "test", "testing", "specs", "spec", "test suite"],
    words: ["test", "tests", "assert", "expect", "spec"],
    kinds: (p) => [...(/(^|\/)tests?\/|test|spec/.test(p) ? ["test file"] : []), ...folder(p, ["tests", "test", "spec"])],
  },
  {
    title: "Configuration",
    names: ["config", "configuration", "configs", "settings", "options", "env"],
    words: ["config", "options", "settings", "env"],
    kinds: (p) => (/\.(toml|ya?ml|json|ini)$/.test(p) ? ["configuration file"] : []),
  },
  {
    title: "Data storage",
    names: ["database", "db", "storage", "persistence", "sql", "store"],
    words: ["db", "store", "sql", "database"],
    kinds: (p) => folder(p, ["db", "store", "storage", "migrations"]),
  },
  {
    title: "Logging",
    names: ["logging", "logs", "log", "tracing"],
    words: ["log", "logging", "trace"],
    kinds: (p) => folder(p, ["log", "logging"]),
  },
  {
    title: "Errors",
    names: ["errors", "error", "error handling", "exceptions", "panics"],
    words: ["error", "err", "panic"],
    kinds: (p) => (/(^|\/)errors?\.rs$/.test(p) ? ["error types file"] : []),
  },
  {
    title: "Search",
    names: ["search", "searching", "find", "lookup", "query"],
    words: ["search", "query", "find"],
    kinds: (p) => folder(p, ["search"]),
  },
  {
    title: "Command line",
    names: ["cli", "command line", "terminal", "args", "flags"],
    words: ["args", "flags", "cli"],
    kinds: (p) => folder(p, ["cli", "flags"]),
  },
];

function findTopic(word: string): MockTopic | null {
  return TOPICS.find((t) => t.names.includes(word)) ?? null;
}

const ORDER: Record<Strength, number> = { strong: 0, likely: 1, mentioned: 2 };
const WEIGHT: Record<Strength, number> = { strong: 8, likely: 3, mentioned: 1 };

/**
 * Why a file matches: strong evidence from its path (a known topic only),
 * Likely from its name and its symbols' names, Mentioned from its text
 * (when there is a text index), one reason per word and kind with a count.
 */
function reasonsFor(list: readonly Entry[], words: readonly string[], topic: MockTopic | null, textIndex: boolean): TopicReason[] {
  const file = list[0];
  const out: TopicReason[] = [];
  if (topic) for (const k of topic.kinds(file.path)) out.push({ text: k, strength: "strong", node: file.id, line: null, count: 1 });
  const name = file.name.toLowerCase();
  for (const w of words) if (name.includes(w)) out.push({ text: `file name has ${w}`, strength: "likely", node: file.id, line: null, count: 1 });
  for (const e of list) {
    if (e.kind !== "symbol") continue;
    const w = words.find((x) => e.name.toLowerCase().includes(x));
    if (!w) continue;
    const first = linesOf(e)[0];
    // Counted where the name is used in the file, as the real reason is.
    const used = list.flatMap(linesOf).filter((l) => l.text.includes(e.name)).length;
    out.push({ text: `name ${e.name} has ${w}`, strength: "likely", node: e.id, line: { line: first.line, text: first.text }, count: Math.max(1, used) });
  }
  if (!textIndex) return out;
  const said = new Map<string, TopicReason>();
  for (const e of list) {
    for (const l of linesOf(e)) {
      const lower = l.text.toLowerCase();
      for (const w of words) {
        if (!lower.includes(w)) continue;
        const verb = l.column === "comment" ? "comment says" : l.column === "string" ? "string says" : "uses";
        const key = `${verb} ${w}`;
        const r = said.get(key);
        if (r) r.count += 1;
        else said.set(key, { text: key, strength: "mentioned", node: e.id, line: { line: l.line, text: l.text }, count: 1 });
      }
    }
  }
  out.push(...said.values());
  return out;
}
