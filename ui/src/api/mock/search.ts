// The mock search commands (#424), as crates/atlas-app/src/repo/search.rs
// answers them: names at once, text and topics after a pause; a newer
// request of a kind makes the older one answer `cancelled`. The names,
// lines and reasons are invented; names are repository text.

import { ApiFailure } from "../backend.ts";
import { mockText } from "./files.ts";
import type {
  NameAnswer,
  NameHit,
  NodeRef,
  TextAnswer,
  TextHit,
  TopicAnswer,
  TopicHit,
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

function entries(nodes: NodeRef[]): Entry[] {
  const out: Entry[] = [];
  nodes.forEach((n, i) => {
    if (n.kind !== "file") return;
    const path = n.path ?? n.name;
    const rank = nodes.length - i;
    out.push({ id: n.id, kind: "file", name: n.name, qualified: path, path, file: n.id, rank });
    (SYMBOLS[n.name] ?? []).forEach((q, k) => {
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
export function searchSymbolOf(nodes: NodeRef[], id: string): { symbol: NodeRef; file: NodeRef } | undefined {
  const e = entries(nodes).find((x) => x.kind === "symbol" && x.id === id);
  const file = e && nodes.find((n) => n.id === e.file);
  if (!e || !file) return undefined;
  return { symbol: { id: e.id, kind: "symbol", name: e.qualified, path: e.path }, file };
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
): MockSearch {
  const lanes = { names: 0, text: 0, topic: 0 };
  const pause = (lane: "text" | "topic", ticket: number) =>
    new Promise<boolean>((done) => setTimeout(() => done(lanes[lane] === ticket), pauseMs));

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
      for (const e of entries(nodes())) {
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
      const words = query.toLowerCase().replaceAll('"', " ").split(/\s+/).filter((w) => w !== "");
      const hits: TextHit[] = [];
      for (const e of entries(nodes())) {
        const fileNode = nodes().find((n) => n.id === e.file);
        // Lines that exist in the mock's file: 3, the first, the middle and the last in turn (#601).
        const count = fileNode ? mockText(fileNode).split("\n").length - 1 : 1;
        const at = Math.max(1, Math.min(count, [3, 1, Math.ceil(count / 2), count][hits.length % 4]));
        const line = `// ${e.name}: the mock line for ${e.qualified}`;
        if (words.length === 0 || !words.every((w) => line.toLowerCase().includes(w.replace(/\*$/, "")))) continue;
        hits.push({
          id: e.id,
          kind: e.kind,
          name: e.name,
          path: e.path,
          file: e.file,
          columns: ["comment"],
          lines: [{ line: at, text: line }],
          matchingLines: 1 + (hits.length % 3 === 1 ? 2 : 0),
        });
      }
      const max = Math.max(1, Math.min(limit, MAX_HITS.text));
      return { query, hits: hits.slice(0, max), cancelled: false, truncated: hits.length > max, ...counted(hits.length), notes: [], ms: 2 };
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
      const files = nodes().filter((n) => n.kind === "file");
      const hits: TopicHit[] =
        word === ""
          ? []
          : files.flatMap((n, i): TopicHit[] => {
              const path = n.path ?? n.name;
              // The first file imports it, the second mentions it, a path with the word is Likely.
              if (i === 0) {
                return [{ file: n.id, path, strength: "strong", reasons: [{ text: `imports ${word}`, strength: "strong", node: n.id, line: { line: 1, text: `use ${word};` }, count: 1 }], moreReasons: 0 }];
              }
              if (path.toLowerCase().includes(word)) {
                return [{ file: n.id, path, strength: "likely", reasons: [{ text: `file name has ${word}`, strength: "likely", node: n.id, line: null, count: 1 }], moreReasons: 0 }];
              }
              if (i === 1) {
                return [{ file: n.id, path, strength: "mentioned", reasons: [{ text: `comment says ${word}`, strength: "mentioned", node: n.id, line: { line: 7, text: `// about ${word}` }, count: 2 }], moreReasons: 1 }];
              }
              return [];
            });
      const count = (s: string) => hits.filter((h) => h.strength === s).length;
      const max = Math.max(1, Math.min(limit, MAX_HITS.topic));
      const known = ["database", "tests", "config", "logging"];
      return {
        query,
        topic: known.includes(word) ? word[0].toUpperCase() + word.slice(1) : null,
        hits: hits.slice(0, max),
        counts: { strong: count("strong"), likely: count("likely"), mentioned: count("mentioned") },
        cancelled: false,
        truncated: hits.length > max,
        total: hits.length,
        totalCapped: false,
        notes: [],
        ms: 30,
      };
    },
  };
}
