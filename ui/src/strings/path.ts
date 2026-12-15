/**
 * The Path between tool (#510, SDD 6.5, decision 0039). Repository text
 * (names, paths) is never put in these strings as HTML: the panel inserts it
 * as text.
 */
export const pathTool = {
  title: "Path between",
  /** Level 1: what it is for. */
  hint: "How one file depends on another: the shortest chains of connections between two nodes.",
  /** Level 2: how to use it. */
  howTo: "Select a file on the map, press Use selection for From, then select another and press it for To.",
  slots: "Two nodes",
  from: "From",
  to: "To",
  empty: "Nothing picked",
  useSelection: "Use selection",
  /** Accessible name of a slot's button. */
  useSelectionFor: (slot: string): string => `Use selection for ${slot}`,
  selectionKind: "Only a file or a symbol can be an end of a path.",
  swap: "Swap",
  clear: "Clear",
  clearSlot: (slot: string): string => `Clear ${slot}`,
  /** A path's weakest link, when Rust says (level 3: how far to trust it). */
  weakest: (c: string): string => `Weakest link: ${c}`,
  possibleBox: "Include Possible connections",
  possibleHint: "Possible connections are guesses: one of several candidates with the same name.",
  withPossible: "Possible connections included.",
  withoutPossible: "Possible connections left out.",
  /** One step: how sure Atlas is of the connection from the file before it. */
  stepVia: (c: string): string => `via a ${c} connection`,
  stepLabel: (path: string, c: string | null): string => (c ? `Fly to ${path}, ${c} connection from the step before` : `Fly to ${path}`),
  needTwo: "Pick two nodes to see how they connect.",
  sameNode: "Both ends are the same node.",
  loading: "Looking for paths…",
  failed: "The paths could not be found.",
  noRepository: "Open a repository to use the tools.",
  linksOff: "Connections are not found yet. The tools will answer once the connections are found.",
  linksUpdating: "Connections are being updated after a change on disk: this answer may be out of date.",
  /** Which way the answer runs, level 3: what the chain means. */
  fromTo: (a: string, b: string): string => `${a} depends on ${b}, through each path below.`,
  toFrom: (a: string, b: string): string =>
    `Nothing links ${a} to ${b}. The other way round, ${b} depends on ${a}, through each path below.`,
  none: (a: string, b: string): string =>
    `No path from ${a} to ${b}, and none from ${b} to ${a}. Both directions were tried.`,
  noneHint: "Static analysis can miss connections, so this does not prove the two are independent.",
  /** The other direction offered when nothing was found. */
  tryOther: (a: string, b: string): string => `Ask from ${b} to ${a}`,
  count: (n: number): string => (n === 1 ? "1 shortest path" : `${n} shortest paths`),
  /** Rust finds at most this many; more may exist. */
  cap: (n: number): string => `Showing the first ${n}; there may be more of the same length.`,
  paths: "Paths",
  /** A path in the list: "Path 2, 4 files". */
  pathName: (i: number, files: number): string => `Path ${i}, ${files} ${files === 1 ? "file" : "files"}`,
  steps: (i: number): string => `Files on path ${i}`,
  flyTo: (path: string): string => `Fly to ${path}`,
  onMap: "The chosen path is lit on the map.",
  /** The legend's label for what the tool lit. */
  label: (a: string, b: string, i: number): string => `Path: ${a} to ${b}, path ${i}`,
};
