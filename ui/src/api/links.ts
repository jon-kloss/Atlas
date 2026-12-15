// The connection and tool queries (#423): what the inspector's connection
// rows, the Connections tab and the tools panel read. Every answer is a
// `links` frame (frame.ts `LinksFrame`): `meta.summary` says which query it
// answers and carries its totals, `meta.grain` whether symbol edges were
// used (open question Q17), `meta.total` the true row count (at most 100,000
// rows are sent). Rust side: crates/atlas-api/src/links.rs.
//
// Kept free of enums and parameter properties so Node's test runner can load
// it (type stripping only).

import type { EdgeKind, NodeId } from "./bindings.ts";
import type { LinksFrame } from "./frame.ts";

export interface LinksApi {
  /**
   * Everything in and out of `node`, every kind and confidence: a file's at
   * file grain, a module's or district's those leaving it, a symbol's at
   * symbol grain. Rows: the other end, `direction`, `edgeKind`, `confidence`,
   * `count` (references); a symbol's `line`.
   */
  getConnections(node: NodeId): Promise<LinksFrame>;
  /** The code sites of the edge `src` to `dst` of `kind`: rows are files with a `line`. */
  getEdgeSites(src: NodeId, dst: NodeId, kind: EdgeKind): Promise<LinksFrame>;
  /**
   * What depends on `node`, to `depth` layers (`null`: 2, at most 16); rows
   * are files with their layer in `depth`. Possible edges only when asked.
   */
  getBlastRadius(node: NodeId, depth: number | null, includePossible: boolean): Promise<LinksFrame>;
  /**
   * The shortest dependency paths between two nodes (`null` or 0: at most
   * 20): rows grouped by path in `group`, step in `count`. The summary's
   * `direction` says which way they run. Two nodes of one file are linked by
   * their own edge (grain `symbol`). Possible edges only with
   * `includePossible` (default false). A step row's `confidence` is that of
   * the edge from the step before; the first row's is the path's weakest link.
   */
  getPathsBetween(from: NodeId, to: NodeId, maxPaths: number | null, includePossible?: boolean): Promise<LinksFrame>;
  /** Cycles, largest first: members by `group`, `count` the place on the drawn loop. */
  listCycles(modules: boolean, includePossible: boolean): Promise<LinksFrame>;
  /** Unused files then symbols (provisional; the summary's `note` says why). */
  listUnused(includePossible: boolean): Promise<LinksFrame>;
  /** Hub files, most depended on first; `count` is their direct non-test dependants. */
  listHubs(includePossible: boolean): Promise<LinksFrame>;
}

/** Forwards every query to the backend `get` resolves to. */
export function linksVia(get: () => Promise<LinksApi>): LinksApi {
  return {
    getConnections: async (node) => (await get()).getConnections(node),
    getEdgeSites: async (src, dst, kind) => (await get()).getEdgeSites(src, dst, kind),
    getBlastRadius: async (node, depth, includePossible) => (await get()).getBlastRadius(node, depth, includePossible),
    getPathsBetween: async (from, to, maxPaths, includePossible) => (await get()).getPathsBetween(from, to, maxPaths, includePossible),
    listCycles: async (modules, includePossible) => (await get()).listCycles(modules, includePossible),
    listUnused: async (includePossible) => (await get()).listUnused(includePossible),
    listHubs: async (includePossible) => (await get()).listHubs(includePossible),
  };
}
