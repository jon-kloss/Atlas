// What the mock answers `getOverview` for a module, district or region, and
// `getRepoOverview` and `listRankedFiles` with (#139): made up from the
// scenario's file nodes, so the numbers agree with each other.

import { sampleColours } from "./fixturePalette.ts";
import { mockEdges } from "./links.ts";
import type { LinksApi } from "../links.ts";
import type { LensId, NodeRef, Overview, Snapshot, Theme, TimeWindow } from "../bindings.ts";
import type { NodeListFrame } from "../frame.ts";

export const SMALL_REGION: NodeRef = { id: "0000000000000008", kind: "region", name: "", path: null };
export const DEEP_MODULE: NodeRef = { id: "0000000000000021", kind: "module", name: "deep", path: "src/deep" };
/** A district of many files, for the windowed list: ids from 0x20000. */
export const BIG_UNIT: NodeRef = { id: "0000000000000030", kind: "unit", name: "big-unit", path: "big" };
export const BIG_UNIT_FILES = 3000;

const hex = (n: number) => n.toString(16).padStart(16, "0");

// As SMALL_UNIT and SMALL_MODULE in fixture.ts (not imported: fixture.ts
// imports this module's scenario nodes).
const UNIT: NodeRef = { id: "0000000000000010", kind: "unit", name: "small", path: null };
const MODULE: NodeRef = { id: "0000000000000020", kind: "module", name: "src", path: "src" };

/** The nodes of the containers `select` accepts in the `inspector` scenario. */
export const CONTAINER_NODES: NodeRef[] = [SMALL_REGION, UNIT, MODULE, DEEP_MODULE, BIG_UNIT];

/** A made-up file the mock keeps under `container`. */
interface MockFile {
  id: string;
  path: string;
  lines: number;
  lang: string;
}

const lang = (path: string) => (path.endsWith(".rs") ? "Rust" : path.endsWith(".py") ? "Python" : "Other");

/** Lines of code the mock gives a file: stable, spread, with ties. */
const linesOf = (n: number) => 20 + ((n * 37) % 11) * 40;

function bigFiles(): MockFile[] {
  return Array.from({ length: BIG_UNIT_FILES }, (_, i) => ({
    id: hex(0x20000 + i),
    path: `big/part${String(i % 40).padStart(2, "0")}/file${String(i).padStart(4, "0")}.rs`,
    lines: linesOf(i),
    lang: "Rust",
  }));
}

function filesOf(all: readonly NodeRef[], container: NodeRef, blockMap = false): MockFile[] {
  if (container.id === BIG_UNIT.id) return bigFiles();
  const mine = all
    .filter((n) => n.kind === "file" && n.path != null && n.id !== "" && (blockMap || Number.parseInt(n.id, 16) < 0x1000))
    .map((n, i) => ({ id: n.id, path: n.path as string, lines: linesOf(Number.parseInt(n.id, 16) + i), lang: lang(n.path as string) }));
  if (container.kind === "module") return mine.filter((f) => f.path.startsWith(`${container.path ?? ""}/`));
  return mine;
}

function languages(files: readonly MockFile[]) {
  const by = new Map<string, { files: number; lines: number }>();
  for (const f of files) {
    const e = by.get(f.lang) ?? { files: 0, lines: 0 };
    e.files += 1;
    e.lines += f.lines;
    by.set(f.lang, e);
  }
  return [...by.entries()]
    .sort((a, b) => b[1].lines - a[1].lines || b[1].files - a[1].files || (a[0] < b[0] ? -1 : 1))
    .map(([name, v]) => ({ name, files: v.files, lines: String(v.lines) }));
}

const sum = (files: readonly MockFile[]) => files.reduce((n, f) => n + f.lines, 0);

/** The overview of a container node of the mock, or `undefined`. */
export function mockContainerOverview(all: readonly NodeRef[], node: NodeRef): Overview | undefined {
  const files = filesOf(all, node);
  if (node.kind === "module") {
    const kids = all.filter((n) => n.kind === "module" && n.path?.startsWith(`${node.path}/`));
    return {
      kind: "module",
      node,
      files: files.length,
      lines: String(sum(files)),
      childModules: kids,
      childModulesTotal: kids.length,
    };
  }
  if (node.kind === "unit") {
    return {
      kind: "unit",
      node,
      files: files.length,
      lines: String(sum(files)),
      modules: all.filter((n) => n.kind === "module").length,
      languages: languages(files),
    };
  }
  if (node.kind === "region") {
    const units = all.filter((n) => n.kind === "unit");
    return {
      kind: "region",
      node,
      units,
      unitsTotal: units.length,
      files: files.length,
      lines: String(sum(files)),
      languages: languages(files),
    };
  }
  return undefined;
}

/** The facts about the whole mock repository. */
export function mockRepoOverview(all: readonly NodeRef[], name: string, units?: number): Overview {
  const files = filesOf(all, SMALL_REGION);
  return {
    kind: "repo",
    name,
    files: files.length,
    lines: String(sum(files)),
    units: units ?? all.filter((n) => n.kind === "unit").length,
    languages: languages(files),
    kinds: files.length > 0 ? [{ kind: "source", files: files.length }] : [],
  };
}

/** The height unit of each lens, as the lens table names it. */
const HEIGHT_UNIT: Record<LensId, string> = {
  structure: "files that depend on it",
  size: "lines",
  dependencies: "files that need it",
  cycles: "files in the cycle",
  unused: "lines that could be removed",
  churn: "lines changed",
  age: "days since added",
  owners: "authors",
  knowledgeRisk: "lines by one person",
  complexity: "complexity of its worst function",
  language: "lines",
  publicApi: "exported symbols",
  custom: "your units",
};

/**
 * Rows as Rust sends them: most lines first for Size, ties by path. The mock
 * has no connections, so the graph lenses' values are 0.
 */
export function mockRankedFiles(all: readonly NodeRef[], node: NodeRef | null, lens: LensId, blockMap = false): NodeListFrame {
  // No container: every file of the repository, as the repository overview counts them.
  const files = filesOf(all, node ?? SMALL_REGION, blockMap)
    .map((f) => ({ ...f, value: lens === "size" || lens === "language" ? f.lines : 0 }))
    .sort((a, b) => b.value - a.value || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  return {
    meta: { total: files.length, valueUnit: HEIGHT_UNIT[lens] },
    rows: files.slice(0, blockMap ? 65_536 : 10_000).map((f) => ({ id: f.id, kind: "file" as const, flags: 0, value: f.value, name: f.path })),
  };
}

/** Match the scenario's graph for graph lenses. The other metrics, like
 * the mock inspector and legend, use deterministic sample values. */
export async function mockBlockMetrics(
  all: readonly NodeRef[],
  ids: string[],
  lens: LensId,
  theme: Theme,
  window: TimeWindow,
  connected: boolean,
  links: LinksApi,
  manyImports = false,
  facts?: Snapshot,
  custom?: readonly number[],
): Promise<NodeListFrame> {
  const files = filesOf(all, SMALL_REGION, true);
  const n = files.length;
  const incoming = new Uint32Array(n);
  const outgoing = new Uint32Array(n);
  if (connected && lens === "dependencies") {
    const pairs = new Set<number>();
    for (const e of mockEdges(n, manyImports)) {
      if (e.confidence === "possible" || !["imports", "calls", "usesType", "inherits"].includes(e.kind)) continue;
      const key = e.src * n + e.dst;
      if (pairs.has(key)) continue;
      pairs.add(key);
      incoming[e.dst]++;
      outgoing[e.src]++;
    }
  }
  const cycles = new Map<string, number>();
  if (connected && lens === "cycles") {
    const { rows, meta } = await links.listCycles(false, false);
    if (meta.summary.query === "cycles") {
      for (const r of rows) cycles.set(r.id, meta.summary.sizes[r.group]);
    }
  }
  const unused = new Map(
    connected && lens === "unused" ? (await links.listUnused(true)).rows.map((r) => [r.id, r] as const) : [],
  );
  const night = theme === "night";
  const quiet = night ? sampleColours.night : sampleColours.blueprint;
  const palette = [sampleColours.orange, sampleColours.sky, sampleColours.green];
  const scale = (value: number, max: number) => Math.log1p(value) / Math.log1p(Math.max(1, max));
  const ramp = (value: number, max: number, two = false) => {
    const [a, b] = two
      ? night ? [0x12405a, 0xe69f00] : [0xcfe3ee, 0xd55e00]
      : night ? [0x10283a, 0x5cc8ff] : [0xd6e8f5, 0x0072b2];
    const t = scale(value, max);
    return "#" + [16, 8, 0].map((s) => {
      const c = Math.round(((a >> s) & 255) * (1 - t) + ((b >> s) & 255) * t);
      return c.toString(16).padStart(2, "0");
    }).join("");
  };
  const maxDegree = (values: Uint32Array) => values.reduce((max, v) => Math.max(max, v), 0);
  const fanIn = maxDegree(incoming);
  const fanOut = maxDegree(outgoing);
  const units = new Map<string, number>();
  const byId = new Map(files.map((f, i) => [f.id, i]));
  for (const f of files) {
    const folder = f.path.split("/")[0];
    if (!units.has(folder)) units.set(folder, units.size % palette.length);
  }
  // Keep raw and rendered values on the same scale and evidence.
  function measure(i: number): [raw: number, max: number, color: string, category?: string] {
    const { id, lines, path, lang } = files[i];
    switch (lens) {
      case "structure":
        // In mockEdges the first n-1 files form one ring, the last is isolated.
        return [connected && n > 2 && i < n - 1 ? n - 2 : 0, n - 2, palette[units.get(path.split("/")[0]) ?? 0]];
      case "size":
        return [lines, 420, ramp(lines, 420)];
      case "dependencies":
        return [incoming[i], fanIn, ramp(outgoing[i], fanOut, true)];
      case "cycles":
        return [cycles.get(id) ?? 0, n, cycles.has(id) ? sampleColours.vermilion : quiet,
          cycles.has(id) ? "In a cycle" : "Not in a cycle"];
      case "unused": {
        const row = unused.get(id);
        return [row?.count ?? 0, 120, !row ? quiet : row.level === "unused" ? sampleColours.vermilion : sampleColours.peach,
          !row ? "In use" : row.level === "unused" ? "Unused" : "Possibly unused"];
      }
      case "language": {
        const category = /[.]tsx?$/.test(path) ? "TypeScript" : /[.]jsx?$/.test(path) ? "JavaScript" : lang;
        const color = lang === "Rust" ? sampleColours.orange : lang === "Python" ? sampleColours.blue :
          category === "TypeScript" ? sampleColours.sky : quiet;
        return [lines, 420, color, category];
      }
      case "churn": {
        const commits = (i + 1) % { days30: 4, days90: 8, days365: 16, all: 24 }[window];
        return [commits * (i % 27 + 1), 621, ramp(commits, 23)];
      }
      case "age":
        return [i % 1460 + 10, 1470, ramp(i % 1460, 1460)];
      case "owners":
        return [i % 4 + 1, 4, palette[i % 3]];
      case "knowledgeRisk":
        return [Math.round(lines / (i % 4 + 1)), 420, ramp(100 / (i % 4 + 1), 100, true)];
      case "complexity":
        return [i % 8 + 1, 8, ramp(i % 48 + 1, 48, true)];
      case "publicApi":
        return [i % 3, 2, i % 3 ? sampleColours.blue : quiet, i % 3 ? "Exports symbols" : "Internal"];
      case "custom": {
        const value = custom?.[i];
        return value == null ? [0, 1, quiet] : [value, 100, ramp(value, 100)];
      }
    }
  }
  const ready = !facts || (
    ["structure", "dependencies", "cycles", "unused"].includes(lens) ? connected && facts.links.measuresCurrent :
    ["churn", "age", "owners"].includes(lens) ? ["ready", "blaming"].includes(facts.history.phase) :
    lens === "knowledgeRisk" ? facts.history.phase === "ready" :
    true
  );
  const rows = ids.flatMap((id) => {
    const i = byId.get(id);
    if (i == null) return [];
    const [raw, max, color, category = ""] = measure(i);
    const available = ready && (lens !== "custom" || custom?.[i] != null);
    const value = facts ? (available ? raw : 0) : scale(raw, max);
    const name = facts ? (available ? category : "") : color;
    return [{ id, value, name, kind: "file" as const, flags: facts && available ? 1 : 0 }];
  });
  return { meta: { total: rows.length, valueUnit: facts ? HEIGHT_UNIT[lens] : "normalised height" }, rows };
}
