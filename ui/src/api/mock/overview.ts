// What the mock backend answers `getOverview` and `listSymbols` with (#138):
// made-up files and symbols that cover each case of the inspector. Names are
// repository text, as in the real thing: one holds HTML.

import { CONTAINER_NODES } from "./containers.ts";
import type { FileOverview, LensValue, NodeRef, Overview, SymbolRow } from "../bindings.ts";

const hex = (n: number) => n.toString(16).padStart(16, "0");
const file = (n: number, name: string, path: string): NodeRef => ({ id: hex(n), kind: "file", name, path });

/** A file with a class, its methods and a function after it. */
export const MAIN = file(1, "main.rs", "src/main.rs");
export const LIB = file(2, "lib.rs", "src/lib.rs");
export const BIG = file(0x50, "big.rs", "src/big.rs");
export const LOGO = file(0x51, "logo.png", "assets/logo.png");
export const BROKEN = file(0x52, "broken.rs", "src/broken.rs");
/** How many symbols `big.rs` has. */
export const BIG_SYMBOLS = 5000;
/** As `INLINE_SYMBOLS` in Rust. */
export const INLINE = 200;

const sym = (n: number, name: string, subkind: string, start: number, end: number, depth = 0): SymbolRow => ({
  id: hex(n),
  name,
  subkind,
  startLine: start,
  endLine: end,
  depth,
});

const MAIN_SYMBOLS: SymbolRow[] = [
  sym(0x100, "Counter", "struct", 3, 6),
  sym(0x101, "new", "method", 9, 11, 1),
  sym(0x102, "bump", "method", 13, 20, 1),
  sym(0x103, "Config", "class", 24, 40),
  sym(0x104, "load", "method", 26, 33, 1),
  sym(0x105, "main", "function", 44, 52),
];
const HTML_SYMBOLS: SymbolRow[] = [sym(0x110, "<img src=x onerror=alert(1)>", "function", 1, 4)];

/** The symbol nodes the mock accepts in `select`. */
export const SYMBOL_NODES: NodeRef[] = [...MAIN_SYMBOLS, ...HTML_SYMBOLS].map((s) => ({
  id: s.id,
  kind: "symbol",
  name: s.name,
  path: "src/main.rs",
}));

/** `big.rs`'s symbols: ids from 0x10000. */
export const bigSymbols = (): SymbolRow[] =>
  Array.from({ length: BIG_SYMBOLS }, (_, i) => sym(0x10000 + i, `function_${i}`, "function", i * 3 + 1, i * 3 + 3));

/** The extra file nodes of the `inspector` scenario. */
export const INSPECTOR_NODES: NodeRef[] = [BIG, LOGO, BROKEN, ...SYMBOL_NODES, ...CONTAINER_NODES];

/**
 * A value for every lens, in the words of the legend. `connected` is false
 * while the connections are not found: the graph lenses then read 0 and the
 * first class, as the real app does (#564).
 */
export function mockLensValues(node: NodeRef, lines: number, connected = true): LensValue[] {
  const n = Number.parseInt(node.id, 16) % 3;
  const cycle = connected && n === 1;
  const unused = connected ? ([null, 40, 60] as const)[n] : null;
  return [
    { lens: "structure", value: connected ? [7, 21, 0][n] : 0 },
    { lens: "size", value: lines },
    { lens: "dependencies", value: connected ? [3, 14, 0][n] : 0 },
    { lens: "cycles", value: cycle ? 3 : 0, class: cycle ? "In a cycle" : "Not in a cycle" },
    {
      lens: "unused",
      value: unused ?? 0,
      class: unused == null ? "In use" : unused === 40 ? "Possibly unused" : "Unused",
    },
  ];
}

const base = (node: NodeRef, connected = true): FileOverview => ({
  node,
  kindOfFile: "source",
  language: "Rust",
  lines: 120,
  bytes: 4200,
  plotCells: 4,
  badges: [],
  lensValues: mockLensValues(node, 120, connected),
  symbols: [],
  symbolsTotal: 0,
});

/** The overview of `id`, or `undefined` for a node the mock has none for. */
export function mockOverview(node: NodeRef | undefined, connected = true): Overview | undefined {
  if (!node) return undefined;
  const id = node.id;
  if (node.kind === "symbol") {
    const row = [...MAIN_SYMBOLS, ...HTML_SYMBOLS, ...bigSymbols()].find((s) => s.id === id);
    if (!row) return undefined;
    const inMain = MAIN_SYMBOLS.includes(row);
    const parent = row.depth > 0 ? (MAIN_SYMBOLS.filter((s) => s.depth === 0 && s.startLine < row.startLine).at(-1) ?? null) : null;
    const owner = inMain ? MAIN : { ...BIG };
    return {
      kind: "symbol",
      node,
      subkind: row.subkind,
      signature: row.subkind === "function" ? `pub fn ${row.name}(args: &[u8]) -> Result<(), Error>` : null,
      file: owner,
      parent: parent ? { id: parent.id, kind: "symbol", name: parent.name, path: "src/main.rs" } : null,
      startLine: row.startLine,
      endLine: row.endLine,
    };
  }
  if (node.kind !== "file") return undefined;
  const o = base(node, connected);
  if (node.id === MAIN.id) return { kind: "file", ...o, symbols: MAIN_SYMBOLS, symbolsTotal: MAIN_SYMBOLS.length };
  if (node.id === BIG.id) {
    return {
      kind: "file",
      ...o,
      lines: 15000,
      plotCells: 8,
      lensValues: mockLensValues(node, 15000, connected),
      symbols: bigSymbols().slice(0, INLINE),
      symbolsTotal: BIG_SYMBOLS,
    };
  }
  if (node.id === LOGO.id) {
    return {
      kind: "file",
      ...o,
      kindOfFile: "asset",
      language: null,
      lines: null,
      bytes: 90_000,
      plotCells: 4,
      lensValues: [{ lens: "size", value: 90_000 }],
    };
  }
  if (node.id === BROKEN.id) {
    return { kind: "file", ...o, badges: ["parseProblem", "veryLarge"], lines: 60_000, plotCells: 8 };
  }
  // The file with HTML in its name: one symbol with HTML in it too.
  if (node.name.includes("<")) {
    return { kind: "file", ...o, symbols: HTML_SYMBOLS, symbolsTotal: 1 };
  }
  return { kind: "file", ...o };
}

/** All symbols of the file `id`, in source order; `undefined` for a non-file. */
export function mockSymbols(id: string): SymbolRow[] | undefined {
  if (id === MAIN.id) return MAIN_SYMBOLS;
  if (id === BIG.id) return bigSymbols();
  if (/^[0-9a-f]{16}$/.test(id)) return [];
  return undefined;
}
