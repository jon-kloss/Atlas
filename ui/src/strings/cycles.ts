// Text of the Cycles and Unused tools (#509, story 27, SDD 6.5). Repository
// text (names, paths) is never put in these strings as HTML: the panel
// inserts it as text.

export const cyclesTool = {
  name: "Cycles",
  // Level 1 (decision 0039): what it is for, and where else it shows.
  hint: "Files or folders that depend on each other in a ring, so none can change without the others. Each ring is listed once, largest first.",
  // Level 2: how to use it, shown once at first contact by story 30's
  // mechanism; nothing shows it yet.
  firstContact: "Choose a ring to light its members on the map and fly to the first one. Choose it again to put the map back.",
  scope: "Between",
  files: "Files",
  modules: "Folders",
  possible: "Include Possible connections",
  possibleHint: "Possible connections are guesses: one of several candidates with the same name. They can add rings that are not real.",
  loading: "Looking for rings…",
  failed: "The cycles could not be found.",
  noRepository: "Open a repository to use the tools.",
  linksOff: "Connections are not found yet. The tools will answer once the connections are found.",
  linksUpdating: "Connections are being updated after a change on disk: this answer may be out of date.",
  /** Level 3 (decision 0039): what the answer says about this repository. */
  summary: (n: string, count: number, largest: string, modules: boolean): string =>
    `${n} ${count === 1 ? "ring" : "rings"} of ${modules ? "folders" : "files"}, the largest with ${largest} members`,
  none: (modules: boolean): string =>
    modules
      ? "No folders depend on each other in a ring. That is a sign of a layered design."
      : "No files depend on each other in a ring. That is a sign of a layered design.",
  staticAnalysis: "Found by static analysis, so some real rings may be missing.",
  list: "Rings, largest first",
  row: (n: number, modules: boolean): string => `${n} ${modules ? "folders" : "files"}`,
  /** A ring's row name: its size and its first member. */
  rowLabel: (n: number, modules: boolean, first: string): string =>
    `Ring of ${n} ${modules ? "folders" : "files"}, starting at ${first}`,
  members: "Members, in the order of the loop",
  /** Under a chosen ring: where it is on the map. */
  onMap: (n: string, count: number): string => `${n} ${count === 1 ? "member is" : "members are"} lit on the map.`,
  /** Under a chosen ring when nothing is lit: why, in the legend's words. */
  noneLit: (notOnMap: string): string => `${notOnMap} not on the map, so nothing is lit.`,
  offLoop: "Also in the ring, not on the loop itself",
  flyTo: (path: string): string => `Fly to ${path}`,
  showAll: (n: number): string => `Show all: ${n} more`,
  /** Under a cut list: "Showing 200 of 4,180 members." */
  shown: (shown: string, total: string): string => `Showing ${shown} of ${total} members.`,
  /** The legend's label for what the tool lit. */
  label: (n: number, modules: boolean): string => `Cycle of ${n} ${modules ? "folders" : "files"}`,
};

export const unusedTool = {
  name: "Unused",
  hint: "Files and symbols nothing depends on: candidates for deleting, or for finding out why nothing uses them.",
  firstContact: "Choose a row to select it on the map. The lists are provisional: read the note before deleting anything.",
  loading: "Looking for unused code…",
  failed: "The unused code could not be found.",
  noRepository: "Open a repository to use the tools.",
  linksOff: "Connections are not found yet. The tools will answer once the connections are found.",
  linksUpdating: "Connections are being updated after a change on disk: this answer may be out of date.",
  provisional: "Provisional",
  provisionalWhy: "These lists may be wrong until the app knows which files are entry points.",
  /** What is never listed (QUESTIONS 45): the count cannot be given yet. */
  /** With no note from the back end the whole list is said here. */
  leftOutAll:
    "Left out: constants and statics, files with an exported symbol, files named like an entry point, and test files. Functions passed as values can still look unused.",
  leftOut: "Also left out: constants and statics. Functions passed as values can still look unused.",
  /** Level 3 (decision 0039). */
  summary: (files: string, filesCount: number, symbols: string, symbolsCount: number): string =>
    `${files} unused ${filesCount === 1 ? "file" : "files"} and ${symbols} unused ${symbolsCount === 1 ? "symbol" : "symbols"}`,
  none: "Nothing is listed as unused. That does not prove every file is used: see what is left out.",
  onlyPossibly: "Nothing is sure to be unused. Some things are possibly unused, below.",
  filesTitle: (n: string): string => `Unused files (${n})`,
  symbolsTitle: (n: string): string => `Unused symbols (${n})`,
  possiblyTitle: (n: string): string => `Possibly unused (${n})`,
  possiblyHint:
    "Only a guess points at these: a name that could mean several things, so the connection is not certain. They may be used.",
  fileKind: "file",
  symbolKind: "symbol",
  select: (path: string): string => `Select ${path}`,
  lines: (n: string): string => `${n} lines`,
  atLine: (n: number): string => `line ${n}`,
  showAll: (n: number): string => `Show all: ${n} more`,
  /** Rust sends at most 100,000 rows. */
  cut: (shown: string, total: string): string => `Showing ${shown} of ${total} rows.`,
};
