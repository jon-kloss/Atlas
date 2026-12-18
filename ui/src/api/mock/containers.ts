// What the mock answers `getOverview` for a module, district or region, and
// `getRepoOverview` and `listRankedFiles` with (#139): made up from the
// scenario's file nodes, so the numbers agree with each other.

import type { LensId, NodeRef, Overview } from "../bindings.ts";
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
