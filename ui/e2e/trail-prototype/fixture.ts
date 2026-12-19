// Synthetic source excerpts only. Identity is the owning file plus symbol ID.
import type { Confidence } from "../../src/api/bindings.ts";
import { layoutCity } from "../../src/workspace/geometry.ts";
import { strength } from "../../src/workspace/relationships.ts";
import type { Display } from "../../src/workspace/scenePlan.ts";

export type FileNode = { id: string; path: string; service: string; module: string };
export type End = { file: FileNode; symbol?: string };
export type Selection = End | { service: string } | { module: string };
export type Direction = "incoming" | "outgoing";
export type Grain = "Service" | "Module" | "File" | "Method";
export type Site = {
  from: End;
  to: End;
  kind: "Calls" | "Imports";
  confidence: Confidence;
  line: number;
  column: number;
  code: string;
  recorded?: string;
};

export function name(node: Selection, grain: Grain = "Method"): string {
  if ("service" in node) return node.service;
  if ("module" in node) return node.module;
  if (grain === "Service") return node.file.service;
  if (grain === "Module") return node.file.module;
  return node.file.path + (grain === "Method" && node.symbol ? "#" + node.symbol : "");
}

export function fixture(large: boolean) {
  const core = [
    ["Store", "web", "request"], ["Store", "cart", "order"],
    ["Billing", "cards", "charge"], ["Billing", "books", "ledger"],
    ["Store", "events", "retry"], ["Billing", "cards", "driver"],
    ["Store", "cart", "batch"], ["Shared", "log", "audit"],
  ];
  // Same plots, IDs and heights as geometry.test.ts in the large case.
  const files = Array.from({ length: large ? 65_536 : core.length }, (_, i) => {
    const folder = "src/group" + (i % 2048);
    const [service, module, stem] = core[i] ?? ["Plugins", folder, ""];
    const path = large ? folder + "/f" + i + ".rs" : module + "/" + stem + ".rs";
    return { id: String(i), path, service, module, value: large ? i % 500 : 15 + (i * 43) % 160 };
  });
  const symbols = ["handle", "submit", "save", "save", "retry", undefined, "flush", "log"];
  const ends: End[] = symbols.map((symbol, i) => ({ file: files[i], symbol }));
  const sites: Site[] = [];
  function call(a: number, b: number, confidence: Confidence, line: number, code: string, column = 1) {
    sites.push({ from: ends[a], to: ends[b], kind: "Calls", confidence, line, column, code });
  }
  call(0, 1, "resolved", 8, "order::submit(req)", 8);
  call(1, 2, "exact", 14, "card.save(); card.save();", 6);
  sites[1].recorded = "2026-12-10";
  call(1, 2, "exact", 14, "card.save(); card.save();", 19);
  call(1, 3, "likely", 17, "ledger.save();", 8);
  call(2, 4, "resolved", 28, "retry(err)");
  call(4, 1, "resolved", 9, "submit(next)");
  call(4, 4, "resolved", 11, "retry(rest)");
  call(6, 3, "resolved", 6, "book.save()", 6);
  call(1, 4, "possible", 21, "dispatch(event)");
  function dependency(from: FileNode, to: FileNode, line: number, code: string) {
    sites.push({ from: { file: from }, to: { file: to }, kind: "Imports",
      confidence: "resolved", line, column: code.lastIndexOf("::") + 3, code });
  }
  dependency(files[1], files[5], 2, "use cards::driver;");
  if (large) {
    for (let i = 8; i < 264; i++) dependency(files[1], files[i], i + 20, "use plugins::f" + i + ";");
    // 4,096 distinct dependants exceed both thresholds of SDD 6.3.
    for (let i = 8; i < 4104; i++) dependency(files[i], files[7], 1, "use log::audit;");
  }
  const starts: Selection[] = [
    ...Array.from(new Set(files.map(f => f.service)), service => ({ service })),
    ...ends.filter(e => e.symbol),
    ...Array.from(new Set(files.map(f => f.module)), module => ({ module })),
  ];
  return { city: layoutCity(files), files, sites, starts, initial: ends[1],
    missing: files[5], hub: large ? files[7] : undefined };
}

export type Graph = ReturnType<typeof fixture>;

// Bound the menu even for an empty search. Each kind gets its own quota.
export function origins(graph: Graph, query: string) {
  const needle = query.trim().toLowerCase();
  const matches = (s: string) => s.toLowerCase().includes(needle);
  const exact = (n: Selection) => Number(name(n).toLowerCase() === needle);
  const result = graph.starts.filter(n => matches(name(n)))
    .sort((a, b) => exact(b) - exact(a)).slice(0, 24);
  for (const file of graph.files) {
    if (matches(file.path)) result.push({ file });
    if (result.length === 48) break;
  }
  return result;
}

function contains(selection: Selection, end: End) {
  if ("service" in selection) return end.file.service === selection.service;
  if ("module" in selection) return end.file.module === selection.module;
  return end.file.id === selection.file.id && (!selection.symbol || selection.symbol === end.symbol);
}

export function neighbours(graph: Graph, selection: Selection, possible: boolean, hubs: boolean) {
  const incoming: Site[] = [], outgoing: Site[] = [];
  let hidden = 0;
  for (const site of graph.sites) {
    if (!possible && site.confidence === "possible") continue;
    const from = contains(selection, site.from), to = contains(selection, site.to);
    if (!from && !to) continue;
    if (from && to && !("file" in selection)) continue;
    if (!hubs && graph.hub && (site.to.file === graph.hub || site.from.file === graph.hub)) {
      hidden++;
      continue;
    }
    if (from) outgoing.push(site);
    if (to) incoming.push(site);
  }
  return { incoming, outgoing, hidden };
}

export function peer(site: Site, direction: Direction) {
  return direction === "incoming" ? site.from : site.to;
}

export function group(sites: Site[], key: (site: Site) => string) {
  const groups = new Map<string, Site[]>();
  for (const site of sites) {
    const id = key(site);
    if (!groups.has(id)) groups.set(id, []);
    groups.get(id)!.push(site);
  }
  return Array.from(groups);
}

export function pair(site: Site) {
  return site.from.file.path + " → " + site.to.file.path;
}

export const pageSize = 5;

// Match the list's top-level ordering. A service bundle can itself span
// hundreds of files, so limit the preview within that page as well.
export function preview(sites: Site[], direction: Direction, grain: Grain, offset: number) {
  if (grain === "Method") return sites.slice(offset, offset + pageSize);
  const rows = group(sites, grain === "File" ? pair : site => name(peer(site, direction), grain));
  const page = rows.slice(offset, offset + pageSize).flatMap(([, refs]) => refs);
  return group(page, pair).slice(0, pageSize).flatMap(([, refs]) => refs);
}

// Never draw a reverse walk as a directed call, or invent a representative
// source file for a container. Highlight member files for container focus.
export function display(selection: Selection, links: ReturnType<typeof neighbours>, flat: boolean): Display {
  const lit = new Set<string>();
  function confidence(direction: Direction) {
    const map = new Map<string, Confidence>();
    for (const site of links[direction]) {
      const id = peer(site, direction).file.id;
      const prior = map.get(id);
      if (!prior || strength[site.confidence] > strength[prior]) map.set(id, site.confidence);
      if (!("file" in selection)) lit.add(peer(site, direction === "incoming" ? "outgoing" : "incoming").file.id);
    }
    return map;
  }
  const incomingConfidence = confidence("incoming"), outgoingConfidence = confidence("outgoing");
  return {
    selection: "file" in selection ? selection.file.id : undefined, flat, labels: "Auto",
    route: [], lit, incomingConfidence, outgoingConfidence,
    incoming: new Set(incomingConfidence.keys()), outgoing: new Set(outgoingConfidence.keys()),
  };
}
