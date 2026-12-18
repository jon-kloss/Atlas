// Mock answers for the connection and tool queries (#423), so interface
// stories can be built before the app holds edges. Made up from a scenario's
// files, the same way every time. With files f0 … f(n-1):
//
// - f(i) imports f(i+1) (Resolved) along f0 … f(n-2);
// - f(n-2) calls f0 (Likely, twice): f0 … f(n-2) are one cycle;
// - f0 uses a type of f(n-1) (Possible only): f(n-1) is possibly unused;
// - f1 changes with f0 (no sites);
// - in a scenario with `manyImports`, f0 also imports f2 … f22 (Resolved), so
//   its Overview has more rows than one section shows (#480). They add no
//   new cycle; f2 … f22 gain f0 as a dependant. They also read and write
//   from f0 (Resolved): not dependencies, so only the Connections tab lists
//   them, enough rows there to need its window (#506).
//
// - in a scenario with `manyImports`, cycles lists four rings of files (12, 7,
//   4 and 2; loops shorter than their members) and three of folders, and
//   unused lists the file f(n-3), 22 unused symbols and 30 possibly unused
//   ones, all nodes `select` knows, so each list needs "Show all" (#509, #549).
//
// - while a SCIP index is used, the first `used` files have Exact imports,
//   calls and type uses (bug #565).
//
// A module, unit or region stands for every file; a symbol for the first file.
// Rust's rules are in crates/atlas-app/src/repo/queries.rs.

import type { Confidence, EdgeKind, LinksMeta, LinksSummary, NodeId, NodeRef } from "../bindings.ts";
import { ApiFailure } from "../backend.ts";
import type { LinkRow, LinksFrame } from "../frame.ts";
import type { LinksApi } from "../links.ts";

interface MockEdge {
  src: number;
  dst: number;
  kind: EdgeKind;
  confidence: Confidence;
  count: number;
}

const DEPENDENCY: readonly EdgeKind[] = ["imports", "calls", "usesType", "inherits"];
const RANK: readonly Confidence[] = ["possible", "likely", "resolved", "exact"];
const KIND_ORDER: readonly EdgeKind[] = [
  "imports",
  "calls",
  "usesType",
  "inherits",
  "reads",
  "writes",
  "sends",
  "receives",
  "loads",
  "configuredBy",
  "tests",
  "generates",
  "changesWith",
];

/** The edges of `n` files, as above. */
export function mockEdges(n: number, manyImports = false, exactFiles = 0): MockEdge[] {
  const out: MockEdge[] = [];
  for (let i = 0; i + 1 < n - 1; i++) out.push({ src: i, dst: i + 1, kind: "imports", confidence: "resolved", count: 1 });
  if (manyImports && n >= 25) {
    for (let i = 2; i <= 22; i++) out.push({ src: 0, dst: i, kind: "imports", confidence: "resolved", count: 1 });
    // Twenty-two ways from f0 to f23 of the same length (f0, f_j, f23), more than the 20 a path query shows.
    for (let i = 1; i <= 21; i++) out.push({ src: i, dst: 23, kind: "imports", confidence: "resolved", count: 1 });
    for (const kind of ["reads", "writes"] as const)
      for (let i = 2; i <= 23; i++) out.push({ src: 0, dst: i, kind, confidence: "resolved", count: 1 });
  }
  if (n >= 3) out.push({ src: n - 2, dst: 0, kind: "calls", confidence: "likely", count: 2 });
  if (n >= 2) out.push({ src: 0, dst: n - 1, kind: "usesType", confidence: "possible", count: 1 });
  if (n >= 2) out.push({ src: 1, dst: 0, kind: "changesWith", confidence: "likely", count: 4 });
  // The files a SCIP index covers (bug #565): their imports, calls and type
  // uses are Exact, as the index gives them; the rest stay as they were.
  for (const e of out) {
    if (e.src < exactFiles && (e.kind === "imports" || e.kind === "calls" || e.kind === "usesType")) e.confidence = "exact";
  }
  return out;
}

const row = (n: NodeRef): LinkRow => ({
  id: n.id,
  kind: n.kind,
  direction: null,
  edgeKind: null,
  confidence: null,
  depth: 0,
  level: null,
  count: 0,
  group: 0,
  line: 0,
  name: n.name,
  path: n.path ?? "",
});

const frame = (rows: LinkRow[], summary: LinksSummary, includePossible: boolean, grain: LinksMeta["grain"] = "file"): LinksFrame => ({
  meta: { total: rows.length, grain, includePossible, summary },
  rows,
});

const accepts = (e: MockEdge, includePossible: boolean) =>
  DEPENDENCY.includes(e.kind) && (includePossible || e.confidence !== "possible");

/**
 * The link queries over `nodes()`. `hasRepo()` false answers `noRepository`,
 * as Rust does before the first open.
 */
export function createMockLinks(
  nodes: () => NodeRef[],
  hasRepo: () => boolean,
  manyImports: () => boolean = () => false,
  /** How many files a SCIP index covers: the first this many have Exact edges. */
  exactFiles: () => number = () => 0,
): LinksApi {
  const files = () => nodes().filter((n) => n.kind === "file");
  const fail = (code: "noRepository" | "notFound", message: string) => new ApiFailure({ code, message: `mock: ${message}` });
  const ready = () => {
    if (!hasRepo()) throw fail("noRepository", "no repository is open");
    const f = files();
    return { f, edges: mockEdges(f.length, manyImports(), exactFiles()) };
  };
  /** The node, and the file indexes it stands for. */
  const find = (f: NodeRef[], id: NodeId): { node: NodeRef; at: number[] } => {
    const node = nodes().find((n) => n.id === id);
    if (!node) throw fail("notFound", `no node ${id}`);
    if (node.kind === "file") return { node, at: [f.indexOf(node)] };
    if (node.kind === "symbol") return { node, at: f.length > 0 ? [0] : [] };
    return { node, at: f.map((_, i) => i) };
  };
  /** Files that depend on each file. */
  const dependants = (edges: MockEdge[], possible: boolean, i: number) =>
    edges.filter((e) => e.dst === i && e.src !== i && accepts(e, possible)).map((e) => e.src);

  return {
    async getConnections(id) {
      const { f, edges } = ready();
      const { node, at } = find(f, id);
      const inside = new Set(at);
      const rows: LinkRow[] = [];
      for (const e of edges) {
        const out = inside.has(e.src) && !inside.has(e.dst);
        const inn = inside.has(e.dst) && !inside.has(e.src);
        if (!out && !inn) continue;
        rows.push({
          ...row(f[out ? e.dst : e.src]),
          direction: out ? "out" : "in",
          edgeKind: e.kind,
          confidence: e.confidence,
          count: e.count,
        });
      }
      rows.sort(
        (a, b) =>
          (a.direction === b.direction ? 0 : a.direction === "out" ? -1 : 1) ||
          KIND_ORDER.indexOf(a.edgeKind!) - KIND_ORDER.indexOf(b.edgeKind!) ||
          RANK.indexOf(b.confidence!) - RANK.indexOf(a.confidence!) ||
          b.count - a.count ||
          a.path.localeCompare(b.path),
      );
      const groups: Extract<LinksSummary, { query: "connections" }>["groups"] = [];
      for (const r of rows) {
        const last = groups[groups.length - 1];
        if (last && last.direction === r.direction && last.kind === r.edgeKind && last.confidence === r.confidence) {
          last.nodes += 1;
          last.references += r.count;
        } else {
          groups.push({ direction: r.direction!, kind: r.edgeKind!, confidence: r.confidence!, nodes: 1, references: r.count });
        }
      }
      return frame(rows, { query: "connections", node, groups }, true, node.kind === "symbol" ? "symbol" : "file");
    },
    async getEdgeSites(src, dst, kind) {
      const { f, edges } = ready();
      const a = find(f, src);
      const b = find(f, dst);
      const e = edges.find((x) => a.at.includes(x.src) && b.at.includes(x.dst) && x.kind === kind);
      const rows =
        e && kind !== "changesWith"
          ? Array.from({ length: e.count }, (_, k) => ({ ...row(f[e.src]), edgeKind: kind, line: 3 + 4 * k }))
          : [];
      return frame(rows, { query: "sites", src, dst, kind }, true);
    },
    async getBlastRadius(id, depth, includePossible) {
      const { f, edges } = ready();
      const { node, at } = find(f, id);
      const d = Math.min(Math.max(0, depth ?? 2), 16);
      const seen = new Set(at);
      let frontier = at;
      const rows: LinkRow[] = [];
      const perDepth: number[] = [];
      for (let layer = 1; layer <= d && frontier.length > 0; layer++) {
        const next = [...new Set(frontier.flatMap((i) => dependants(edges, includePossible, i)))].filter((i) => !seen.has(i)).sort((x, y) => x - y);
        next.forEach((i) => seen.add(i));
        if (next.length > 0) perDepth.push(next.length);
        for (const i of next) rows.push({ ...row(f[i]), depth: layer });
        frontier = next;
      }
      rows.sort((a, b) => a.depth - b.depth || a.path.localeCompare(b.path));
      const district = nodes().find((n) => n.kind === "unit") ?? { id: "0000000000000010" as NodeId, kind: "unit" as const, name: "mock", path: null };
      const perDistrict = rows.length > 0 ? [{ district, count: rows.length }] : [];
      return frame(rows, { query: "blastRadius", node, depth: d, perDepth, perDistrict }, includePossible, node.kind === "symbol" ? "symbol" : "file");
    },
    async getPathsBetween(from, to, maxPaths, includePossible = false) {
      const { f, edges } = ready();
      const a = find(f, from);
      const b = find(f, to);
      // Every shortest path, as Rust: a breadth-first search keeping all the parents on a shortest way, then the paths in order.
      const cap = maxPaths ? Math.min(maxPaths, 20) : 20;
      const shortest = (x: number, y: number): number[][] => {
        const dist = new Map<number, number>([[x, 0]]);
        const parents = new Map<number, number[]>();
        let frontier = [x];
        while (frontier.length > 0 && !dist.has(y)) {
          const next: number[] = [];
          for (const n of frontier) {
            for (const e of edges) {
              if (e.src !== n || !accepts(e, includePossible)) continue;
              if (!dist.has(e.dst)) {
                dist.set(e.dst, dist.get(n)! + 1);
                next.push(e.dst);
              }
              if (dist.get(e.dst) === dist.get(n)! + 1) {
                const ps = parents.get(e.dst) ?? [];
                if (!ps.includes(n)) ps.push(n);
                parents.set(e.dst, ps);
              }
            }
          }
          frontier = next;
        }
        if (!dist.has(y)) return [];
        // A path can span thousands of files. Walk the parent lists in
        // order with an explicit stack instead of one JS call per stop.
        for (const ps of parents.values()) ps.sort((u, v) => u - v);
        const out: number[][] = [];
        const stack = [{ node: y, next: 0 }];
        while (stack.length && out.length < cap) {
          const top = stack[stack.length - 1]!;
          const parent = parents.get(top.node)?.[top.next++];
          if (top.node === x) out.push(stack.map((s) => s.node).reverse());
          if (parent === undefined) stack.pop();
          else stack.push({ node: parent, next: 0 });
        }
        return out;
      };
      const [x, y] = [a.at[0], b.at[0]];
      // As Rust: `null` or 0 asks for the default (at most 20).
      const ask = x !== undefined && y !== undefined && x !== y;
      let found = ask ? shortest(x, y) : [];
      let direction: "fromTo" | "toFrom" | "none" = "fromTo";
      if (ask && found.length === 0) {
        found = shortest(y, x);
        direction = found.length > 0 ? "toFrom" : "none";
      } else if (!ask) {
        direction = "none";
      }
      found = found.slice(0, cap);
      // As Rust: a step carries the strongest accepted edge from the step before, the first row the weakest link.
      const link = (x: number, y: number): Confidence =>
        edges.filter((e) => e.src === x && e.dst === y && accepts(e, includePossible)).map((e) => e.confidence).sort((p, q) => RANK.indexOf(q) - RANK.indexOf(p))[0] ?? "possible";
      const rows = found.flatMap((path, g) => {
        const links0 = path.slice(1).map((i, k) => link(path[k]!, i));
        const weakest = [...links0].sort((p, q) => RANK.indexOf(p) - RANK.indexOf(q))[0] ?? null;
        return path.map((i, step) => ({ ...row(f[i]), group: g, count: step, confidence: step === 0 ? weakest : links0[step - 1]! }));
      });
      return frame(rows, { query: "paths", from: a.node, to: b.node, direction, paths: found.length }, includePossible);
    },
    async listCycles(modules, includePossible) {
      const { f } = ready();
      if (manyImports() && f.length >= 25) {
        // Shapes the real index gives (#549): rings of different sizes, each
        // with a loop that is a short subset of its members, and folder rings
        // with full paths. They are independent of the edges above.
        const pool = modules ? nodes().filter((n) => n.kind === "module" && (n.path ?? "").startsWith("crates/")) : f;
        const spec = modules ? [{ size: 3, loop: 3 }, { size: 2, loop: 2 }, { size: 2, loop: 2 }] : [{ size: 12, loop: 9 }, { size: 7, loop: 5 }, { size: 4, loop: 4 }, { size: 2, loop: 2 }];
        const rows: LinkRow[] = [];
        let at = 0;
        spec.forEach((r, group) => {
          pool.slice(at, at + r.size).forEach((n, i) => rows.push({ ...row(n), group, count: i < r.loop ? i + 1 : 0 }));
          at += r.size;
        });
        return frame(rows, { query: "cycles", modules, sizes: spec.map((r) => r.size) }, includePossible);
      }
      const size = f.length - 1;
      if (modules || size < 2) return frame([], { query: "cycles", modules, sizes: [] }, includePossible);
      const rows = f.slice(0, size).map((n, i) => ({ ...row(n), count: i + 1 }));
      rows.sort((a, b) => a.path.localeCompare(b.path));
      return frame(rows, { query: "cycles", modules, sizes: [size] }, includePossible);
    },
    async listUnused(includePossible) {
      const { f } = ready();
      const last = f.length >= 2 ? f[f.length - 1] : undefined;
      const sure: LinkRow[] = [];
      const maybe: LinkRow[] = [];
      if (manyImports() && f.length >= 25) {
        sure.push({ ...row(f[f.length - 3]), level: "unused", count: 120 });
        const symbols = nodes().filter((n) => n.kind === "symbol");
        symbols.filter((n) => n.name.startsWith("util::helper_")).forEach((n, i) => sure.push({ ...row(n), level: "unused", line: 10 + 3 * i }));
        if (includePossible)
          symbols.filter((n) => n.name.startsWith("util::maybe_")).forEach((n, i) => maybe.push({ ...row(n), level: "possiblyUnused", line: 7 + 5 * i }));
      }
      const rows = [...sure, ...(last && includePossible ? [{ ...row(last), level: "possiblyUnused" as const, count: 40 }] : []), ...maybe];
      return frame(
        rows,
        {
          query: "unused",
          files: sure.length > 0 ? 1 : 0,
          possiblyUnusedFiles: last ? 1 : 0,
          symbols: sure.length > 0 ? sure.length - 1 : 0,
          possiblyUnusedSymbols: manyImports() && f.length >= 25 ? 30 : 0,
          // As Rust words it (PROVISIONAL_NOTE in atlas-api).
          note:
            "Found by static analysis and provisional until entry points and adapters exist: main functions, test runners, framework handlers and scripts can look unused. Files with an exported symbol, entry-named files and test files are never listed.",
        },
        includePossible,
        "symbol",
      );
    },
    async listHubs(includePossible) {
      const { f } = ready();
      return frame([], { query: "hubs", nonTestFiles: f.length }, includePossible);
    },
  };
}
