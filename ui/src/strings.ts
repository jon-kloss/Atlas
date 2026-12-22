// Every visible string of the web layer (#136; the first story to add them
// sets the layout, later ones add their own blocks). Strings that take a
// value are functions, so a count and its noun stay together. Repository text
// (paths, names, messages from the index) is never put in here: components
// insert it as text.

import { blastLabel } from "./strings/wording.ts";

/** The status area, its notices and the parse-problem list (#136). */
export const statusStrings = {
  regionLabel: "Status",
  noRepository: "No repository open",
  /** Stage names follow SDD 18.2's "Appears on screen" column. */
  stage: {
    walk: "ground and plots",
    place: "buildings",
    parse: "floors",
    resolve: "connections",
    adapt: "beacons and docks",
    history: "history",
    measure: "heights",
    import: "imports",
  },
  indexing: "Indexing",
  indexingStage: (stage: string) => `Indexing: ${stage}`,
  indexingCount: (stage: string, done: string, total: string) =>
    `Indexing: ${stage}, ${done} of ${total}`,
  indexingDone: (stage: string, done: string) => `Indexing: ${stage}, ${done}`,
  ready: (files: string, n: number) => `Ready: ${files} ${n === 1 ? "file" : "files"}`,
  readyEmpty: "Ready",
  /**
   * Ready, while the connections are found after the city is shown, followed
   * through a change on disk, or measured (#422, SDD 17.3 "buildings, then
   * connections").
   */
  readyLinks: (files: string, n: number, what: string) =>
    `Ready: ${files} ${n === 1 ? "file" : "files"}, ${what}`,
  links: {
    resolving: "finding connections",
    updating: "updating connections",
    measuring: "measuring connections",
  },
  /**
   * A SCIP index given for the repository (#457, SDD 18.3): what it gave,
   * or why it is not used. `file` is the index file's name.
   */
  scip: {
    reading: (file: string) => `SCIP: reading ${file}`,
    importing: (file: string) => `SCIP: using ${file}`,
    used: (used: string, documents: string, n: number) =>
      `SCIP: ${used} of ${documents} ${n === 1 ? "document" : "documents"} used`,
    /** Said in plain words: documents that were not used, and why. */
    stale: (count: string) => `${count} skipped because the file changed after the index was made`,
    empty: (count: string) => `${count} read but gave no exact connection`,
    replaced: (files: string, n: number) =>
      `${files} ${n === 1 ? "file" : "files"} changed since, found by static analysis`,
    refused: (reason: string) => `SCIP not used: ${reason}`,
    /** The name of the line for a screen reader and the keyboard. */
    label: "SCIP index status",
    dropped: "SCIP: replaced after a large change; read again at the next open",
  },
  /**
   * Its introduction at first contact (decision 0039), shown by the
   * introductions in ui/src/intro (#368).
   */
  scipIntro:
    "Connections come from static analysis. Point Atlas at a SCIP index of this repository and the files it covers get exact connections; the status area says how many documents were used.",
  /** Ready, while the git history is read after the city is shown (#443). */
  history: {
    reading: (commits: string) => `reading history: ${commits} commits`,
    readingStart: "reading history",
    blame: (done: string, total: string) => `reading history: blame ${done} of ${total} files`,
    blameStart: "reading history: blame",
    failed: "history could not be read",
  },
  /**
   * SDD 17.3 "Shallow clone": the history stops at `date`, so the lenses
   * that use it (SDD 9) only cover what is there.
   */
  shortHistory: (date: string) =>
    `History is short: it goes back to ${date}. Lenses that use git history cover only that.`,
  shortHistoryUnknown:
    "This repository needs more git history: lenses that use it cover only what is there.",
  updating: "Updating",
  indexError: "Index error",
  problemCount: (count: string, n: number) =>
    `${count} parse ${n === 1 ? "problem" : "problems"}`,
  frameRate: (fps: number) => `${fps} fps`,
  // Notices.
  noticesLabel: "Notices",
  dismiss: "Dismiss",
  notGit:
    "Not a git repository: layout order uses paths; history features are off.",
  lowPower: "Low-power mode is on: 2D, no bloom, 30 frames per second.",
  indexErrorTitle: "The index failed",
  logPath: "Log file",
  rebuild: "Rebuild index",
  rebuilding: "Rebuilding",
  rebuildFailed: "Could not start a rebuild.",
  lastGoodMap: "The map shows the last good index.",
  noIndex: "No index is available yet.",
  // The parse-problem list.
  problemsTitle: "Parse problems",
  problemsClose: "Close",
  problemsLoading: "Loading the list",
  problemsFailed: "Could not load the list.",
  problemsMore: (shown: string, total: string) => `Showing the first ${shown} of ${total}`,
  problemReason: "syntax errors",
  problemRowLabel: (path: string) => `Go to ${path}`,
} as const;

/** The first-launch screen and the empty-repository drop target (#137, SDD 17.3, 21). */
export const firstStrings = {
  panelLabel: "First launch",
  /** SDD 17.3, word for word. `atlas .` is set in code type around it. */
  dropBefore: "Drop a folder, or run ",
  dropCommand: "atlas .",
  dropAfter: " in a project",
  dropTarget: "Drop target",
  emptyRepo: "This repository has no files yet.",
  recentTitle: "Recent repositories",
  recentNone: "No recent repositories yet.",
  recentListLabel: "Recent repositories",
  open: (name: string) => `Open ${name}`,
  forget: "Forget",
  forgetLabel: (name: string) => `Forget ${name}`,
  missing: "Folder not found",
  openFailed: "Could not open that repository.",
  gone: "That folder is not there any more.",
  // Why a drop opened nothing.
  notice: {
    several: "Drop one folder at a time.",
    notAFolder: "That is not a folder.",
    unreadable: "That folder could not be read.",
  },
} as const;

/** Open in editor (#146). */
export const editorStrings = {
  open: "Open in editor",
  buttonTitle: "Open in editor (Ctrl+Enter, Cmd+Enter on a Mac)",
  disabledKind: "Only a file or a symbol opens in an editor.",
  disabledNothing: "Select a file or a symbol to open it in an editor.",
  /** When Rust gave no message of its own. */
  failed: "Could not open the editor. Is it installed?",
  noticeLabel: "Editor",
  settings: "Choose default editor",
  current: (name: string) => `Editor · ${name}`,
  suggested: (name: string) => `Suggested · ${name}`,
  detected: "Detected",
  other: "Other editors",
  none: "No editors detected. Select one manually or add a local editor.",
  override: "A startup option sets the editor for this session. Changes apply on the next normal start.",
  custom: "Choose an executable…",
  args: "Arguments, one per line",
  hint: "Include {path} once. Use {path}:{line}:{column} or separate --line, {line}, --column, {column} and {path} lines.",
  choose: "Browse and save",
  save: "Save default",
  cancel: "Cancel",
  dismiss: "Dismiss",
  unavailable: "Could not load editor settings.",
  failedSave: "Could not save the editor. Check your settings.",
  loading: "Looking for editors…",
} as const;

/** The map's input surface (#132). */
export const mapStrings = {
  /** Names the map for assistive technology; Tab enters it. */
  surfaceLabel: "Map. Tab to focus a building, arrow keys to move, Enter to select",
};

/** The inspector and its Overview tab (#138). */
export const inspectorStrings = {
  regionLabel: "Inspector",
  tabsLabel: "Inspector tabs",
  tabOverview: "Overview",
  loading: "Loading",
  failed: "Could not load the overview.",
  noOverview: "No overview for this kind of selection yet.",
  kindFile: "File",
  kindSymbol: "Symbol",
  /** The shape of a building by kind of file (SDD 4.1). */
  fileKind: {
    source: "Source, tower",
    test: "Test, tower with hatched roof",
    data: "Data definitions, hall",
    config: "Configuration, tile",
    asset: "Asset, drum",
    doc: "Documentation, slab",
    generated: "Generated, ghost",
    vendored: "Vendored, ghost",
  },
  metricsLabel: "File facts",
  rowKind: "Kind of file",
  rowLanguage: "Language",
  rowLines: "Lines of code",
  rowSize: "Size on disk",
  rowPlot: "Plot size",
  plotSize: (cells: number) => `${cells} x ${cells} cells`,
  lines: (n: string) => n,
  badge: {
    parseProblem: "Parse problems",
    structureOnly: "Structure only",
    veryLarge: "Very large",
    notParsedTooLarge: "Not parsed: too large",
  },
  badgesLabel: "Notes about this file",
  lensesLabel: "Lens values",
  lensName: {
    structure: "Structure",
    size: "Size",
    dependencies: "Dependencies",
    cycles: "Cycles",
    unused: "Unused",
    churn: "Churn",
    age: "Age",
    owners: "Owners",
    knowledgeRisk: "Knowledge risk",
    complexity: "Complexity",
    language: "Language",
    publicApi: "Public API",
    custom: "Custom",
  },
  lensSizeLines: (n: string) => `${n} lines of code`,
  lensSizeBytes: (n: string) => `${n} on disk`,
  /** A graph lens's value (#444), e.g. "Structure: 12 files that depend on it". */
  lensGraphValue: (lens: string, n: string, unit: string) => `${lens}: ${n} ${unit}`,
  /** A class lens's value, e.g. "Unused: Possibly unused, 40 lines that could be removed". */
  lensClassValue: (lens: string, cls: string, n: string, unit: string) => `${lens}: ${cls}, ${n} ${unit}`,
  /** The height unit of each lens, as the lens table names it. */
  lensHeightUnit: {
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
  },
  symbolsTitle: (n: string) => `Symbols (${n})`,
  symbolsLabel: "Symbols in source order",
  symbolsNone: "No symbols found.",
  symbolsLoading: "Loading all symbols",
  symbolsPartial: (shown: string, total: string) => `Showing the first ${shown} of ${total}`,
  symbolRowLabel: (name: string, kind: string, line: string) => `${kind} ${name}, line ${line}. Go to it`,
  symbolLine: (line: string) => `line ${line}`,
  symbolKind: {
    function: "function",
    method: "method",
    class: "class",
    struct: "struct",
    trait: "trait",
    interface: "interface",
    enum: "enum",
    constant: "constant",
    type: "type",
  },
  // The Symbol overview.
  rowSignature: "Signature",
  rowKindOfSymbol: "Kind",
  rowLinesOfSymbol: "Lines",
  rowLength: "Length",
  rowContainedIn: "Inside",
  rowFile: "File",
  signatureNone: "Not available",
  symbolLines: (start: string, end: string) => `${start} to ${end}`,
  symbolLength: (n: number) => `${n} ${n === 1 ? "line" : "lines"}`,
  // Module, district, region and repository overviews (#139).
  kindModule: "Module",
  kindUnit: "District",
  kindRegion: "Region",
  shapeTitle: "Shape",
  emptyNoRepo: "Open a repository to see its shape here.",
  emptyError: "Indexing stopped before an index was ready, so there is no overview yet.",
  overviewUnavailable: "Indexing stopped. The overview is unavailable.",
  shapeLabel: "Shape of the repository",
  rowFiles: "Files",
  rowLinesTotal: "Lines of code",
  rowUnits: "Districts",
  rowModules: "Modules",
  languagesTitle: "Languages",
  languagesLabel: "Languages by lines of code",
  languageHead: "Language",
  languageFilesHead: "Files",
  languageLinesHead: "Lines",
  languageShareHead: "Share of lines",
  languageShare: (pct: string) => `${pct} of lines`,
  languagesNone: "No languages found.",
  kindsTitle: "Kinds of file",
  kindsLabel: "Files by kind",
  childModulesTitle: (n: string) => `Modules (${n})`,
  childModulesLabel: "Modules inside",
  childUnitsTitle: (n: string) => `Districts (${n})`,
  childUnitsLabel: "Districts inside",
  childLink: (name: string) => `Go to ${name}`,
  edgesNone: "None found.",
  edgesShowAll: "Show all",
  importsTitle: (n: string) => `Imports (${n})`,
  usedByTitle: (n: string) => `Used by (${n})`,
  callersTitle: (n: string) => `Callers (${n})`,
  calleesTitle: (n: string) => `Callees (${n})`,
  connectionsOutTitle: (n: string) => `Connections out (${n})`,
  connectionsInTitle: (n: string) => `Connections in (${n})`,
  confidence: { exact: "exact", resolved: "resolved", likely: "likely", possible: "possible" },
  edgeReferences: (n: number) => `${n} references`,
  edgeRowLabel: (name: string, confidence: string, n: number) =>
    `${name}, ${confidence}${n > 1 ? `, ${n} references` : ""}. Go to it`,
  childrenPartial: (shown: string, total: string) => `Showing the first ${shown} of ${total}`,
  rankedTitleModule: (n: string) => `Files (${n})`,
  rankedTitleUnit: (n: string) => `Top files (${n})`,
  rankedLabel: (lens: string) => `Files ranked by the ${lens} lens`,
  rankedRowLabel: (path: string, value: string | null) =>
    value == null ? `${path}. Go to it` : `${path}, ${value}. Go to it`,
  rankedValueLines: (n: string) => `${n} lines`,
  /** A ranked value in another lens's height unit, e.g. "12 files that depend on it". */
  rankedValue: (n: string, unit: string) => `${n} ${unit}`,
  rankedNone: "No files here.",
  rankedFailed: "Could not load the files.",
  rankedPartial: (shown: string, total: string) => `Showing the first ${shown} of ${total}`,
  rankedNotMeasured: "The connections are not measured yet: values may be 0 or out of date.",
  fileLink: (name: string) => `Select file ${name}`,
  parentLink: (name: string) => `Select ${name}`,
} as const;

/** The Code tab of the inspector (#143). */
export const codeStrings = {
  tabCode: "Code",
  showCode: "Show code",
  openFilesLabel: "Open files",
  closeTab: (name: string) => `Close ${name}`,
  widen: "Widen the inspector",
  narrow: "Narrow the inspector",
  editorLabel: (name: string) => `Source of ${name}`,
  failed: "Could not open the file.",
  allUnsaved: "All 20 tabs have unsaved changes. Save or close one to open another file.",
  nothingOpen: "Select a file or a symbol to read its code.",
  readOnly: {
    tooLarge: "Read-only: the file is over 5 MB.",
    tooManyLines: "Read-only: the file has over 100,000 lines.",
    notUtf8: "Read-only: the file is not UTF-8 text.",
    binary: "Binary file.",
    notWritable: "Read-only: Atlas cannot write this file.",
  },
  binaryTitle: "Binary file",
  binaryNote: "Atlas shows no text for this file.",
  rowName: "Name",
  rowSize: "Size on disk",
  rowKind: "Kind",
  kindBinary: "Binary",
  kindTooBig: "Text, too large to show",
  tooBig: (limit: string) => `The file is over ${limit}, so its text is not loaded.`,
  size: (n: string) => `${n} bytes`,
  // Editing (#144).
  unsaved: "unsaved",
  save: "Save",
  saving: "Saving…",
  editHelp: "Ctrl+S or Cmd+S saves. Ctrl+F or Cmd+F finds and replaces. Esc then Tab leaves the editor.",
  saved: "Saved.",
  /** The line a search hit or a connection asked for, read out when it is marked (#601). */
  jumpedTo: (line: number): string => `Line ${line}.`,
  reloaded: "The file changed on disk and was reloaded.",
  deletedOnDisk: "The file was deleted on disk. Save writes it again.",
  saveFailed: "Could not save the file.",
  refused: {
    tooLarge: "Not saved: the file is over 5 MB.",
    tooManyLines: "Not saved: the file has over 100,000 lines.",
    notUtf8: "Not saved: the file is not UTF-8 text.",
    binary: "Not saved: binary file.",
    notWritable: "Not saved: Atlas cannot write this file.",
  },
  changedOnDisk: "The file changed on disk and you have unsaved edits.",
  deletedWithEdits: "The file was deleted on disk and you have unsaved edits.",
  reload: "Reload",
  reloadHint: "Drop my edits and load the file from disk",
  keepMine: "Keep mine",
  keepMineHint: "Keep editing; the next save overwrites the file on disk",
  compare: "Compare",
  closeCompare: "Back to the editor",
  compareDisk: "On disk",
  compareMine: "Your edits",
  compareLoading: "Reading the file on disk…",
  closeTabTitle: (name: string) => `Save changes to ${name}?`,
  closeTabBody: "Your edits are lost if you close the tab without saving.",
  closeWindowTitle: "Save changes before closing Atlas?",
  closeWindowBody: (n: number) => `${n === 1 ? "One file has" : `${n} files have`} unsaved edits:`,
  saveAll: "Save all",
  discard: "Discard",
  discardAll: "Discard all",
  cancel: "Cancel",
} as const;

/** The docked arrangement (#128). */
export const docked = {
  inspector: "Inspector",
  expandInspector: "Expand inspector",
  noticeTitle: "Transparent layer not available.",
  noticeBody:
    "Atlas is using the docked layout: the map has its own area and the panels sit around it.",
  dismiss: "Dismiss",
} as const;

/** Tool rail and the Lenses panel (#135). */
export const rail = {
  label: "Tool rail",
  lenses: "Lenses",
  lensesPanel: "Lenses",
  lensesGroup: "Lens",
  lensesHint: "Choose what colour and height show on the map.",
  loading: "Loading lenses…",
  loadFailed: "The lenses could not be listed.",
};

/** Legend, bottom left (#135, SDD 9). */
export const legend = {
  label: "Legend",
  lens: "Lens",
  scaleLow: "Fewer",
  scaleHigh: "More",
  noValues: "Colours appear when the index is ready.",
  unitList: "Units",
  /** "and 3 more" after the chips. */
  more: (n: number): string => `and ${n} more`,
  /** The colour bar's range, e.g. "3 to 2,480 lines". */
  range: (min: string, max: string, unit: string): string => `${min} to ${max} ${unit}`,
  /** The bar's accessible name. */
  barLabel: (unit: string): string => `Colour scale in ${unit}, Fewer to More`,
  /** The two-hue bar's accessible name (SDD 9: a good and a bad end). */
  twoHueLabel: (unit: string): string => `Colour scale in ${unit}, from few (good) to many (bad)`,
  classList: "Classes",
  /** The range of the heights after the height sentence, e.g. "0 to 21 files that depend on it". */
  heightRange: (min: string, max: string, unit: string): string => `Range: ${min} to ${max} ${unit}.`,
  /** A class chip's count, e.g. "8 files". */
  classFiles: (n: string, count: number): string => `${n} ${count === 1 ? "file" : "files"}`,
  /** Notes for a lens whose values come from the connections (#444). */
  connectionsOff: "Needs the connections between files, which are not available yet: every file shows 0.",
  connectionsResolving: "The connections between files are being found: values appear when they are measured.",
  connectionsStale: "Waiting for the connections to be measured: values may be missing or from before the last change.",
  shapes: "Shapes",
};

/**
 * Introductions of the graph lenses (decision 0039, three levels), kept
 * here; ui/src/intro (#368) shows them.
 * Level 1: found in the Lenses panel next to Structure and Size. Level 2:
 * choosing one is a click; the legend explains colour and height. Level 3:
 * the question each answers about this repository.
 */
export const lensIntro = {
  dependencies:
    "Which files does everything lean on, and which lean on many others? Tall towers are needed by many files; orange ones need many.",
  cycles:
    "Do files depend on each other in a loop? Coloured towers are in a cycle; the taller, the more files the loop takes in.",
  unused:
    "What could be deleted? Coloured towers have nothing that uses them; light ones only uncertain connections. Provisional until entry points exist.",
  structure:
    "How is this repository built, and what holds it up? Colour shows the unit, height how many files depend on each one.",
};

/** The legend's first line while a set is lit (#348, usability ideas 5.4). */
export const highlight = {
  /** "Lit: 38 files in 3 districts". */
  lit: (files: string, filesCount: number, districts: string, districtsCount: number): string =>
    `Lit: ${files} ${filesCount === 1 ? "file" : "files"} in ${districts} ${districtsCount === 1 ? "district" : "districts"}`,
  /** Ids of the request that light nothing, e.g. "2 not on the map". */
  notOnMap: (n: string): string => `${n} not on the map`,
  dimmed: "Dimmed: everything else",
  clear: "Clear",
  /** The Clear button's accessible name; starts with its visible text. */
  clearLabel: "Clear highlight",
};

/** The building shapes by kind of file (SDD 4.1). */
export const shapes = {
  heading: "Shape shows the kind of file",
  tower: "Tower: source code",
  testTower: "Tower with hatched roof: tests",
  hall: "Hall: data definitions",
  tile: "Tile: configuration",
  drum: "Drum: assets",
  slab: "Slab: documentation",
  ghost: "Ghost: generated or vendored",
};

/** Highways on the map (#454, decision 0039). Introduction text only:
 * nothing shows it until the shared teaching mechanism (story 30). */
export const highways = {
  /** Level 1: what they are, the first time they appear. */
  intro: "Highways show which parts of the code use which. The wider the road, the more connections.",
  /** Level 2: there is no control; the zoom level picks the detail. */
  howTo: "Zoom out for highways between districts, in for highways between modules. Closer in they give way to the buildings.",
  /** Level 3: the question about the repository they answer. */
  question: "Which parts of this repository depend on each other, and how much?",
};

/** The Connections tab (#448, SDD 6.5, 17.1). Repository text is inserted as text. */
export const connectionsStrings = {
  tab: "Connections",
  /** Level 2 of decision 0039: the first contact line, shown by story 30. */
  intro: "Everything this uses and everything that uses it. Click a row to see the code.",
  regionLabel: "Connections",
  listLabel: "Connections list",
  loading: "Loading connections",
  failed: "Could not load the connections.",
  notReady: "Connections are not found yet.",
  none: "No connections found.",
  updating: "Updating connections",
  direction: { out: "This uses", in: "Used by" },
  /** "3 files" or "1 file"; a symbol or a container counts its other ends. */
  files: (n: string, count: number): string => `${n} ${count === 1 ? "file" : "files"}`,
  references: (n: string, count: number): string => `${n} ${count === 1 ? "reference" : "references"}`,
  kind: {
    imports: "Imports",
    calls: "Calls",
    usesType: "Uses a type of",
    inherits: "Inherits",
    reads: "Reads",
    writes: "Writes",
    sends: "Sends to",
    receives: "Receives from",
    loads: "Loads",
    configuredBy: "Configured by",
    tests: "Tests",
    generates: "Generates",
    changesWith: "Changes together with",
  },
  confidence: { possible: "Possible", likely: "Likely", resolved: "Resolved", exact: "Exact" },
  showPossible: "Show possible connections",
  /** "12 possible hidden". */
  possibleHidden: (n: string): string => `${n} possible hidden`,
  /** A row's accessible name. */
  rowLabel: (path: string, kind: string, confidence: string, refs: string): string =>
    `${path}, ${kind}, ${confidence}, ${refs}`,
  partial: (shown: string, total: string): string => `Showing ${shown} of ${total} connections.`,
  openFailed: "Could not open the code for this connection.",
};

/**
 * First open (#367; SDD 11.1, 11.2; decision 0040): the briefing, the
 * "Show me around" tour and its stops. The sentences inside rows and stops
 * come from Rust (atlas-index's templates); only the frame is here.
 */
export const firstOpenStrings = {
  briefingLabel: "Briefing",
  briefingTitle: "Briefing",
  linksPending: "Connections are still being found: landmarks, paths and boundaries fill in when they are.",
  /** The fold that holds the rows after the short form. */
  more: "More about this repository",
  less: "Fewer details",
  row: {
    whatThisIs: "What this is",
    parts: "Its parts",
    frontDoor: "Front door",
    landmarks: "Landmarks",
    outsideWorld: "Outside world",
    whereTheActionIs: "Where the action is",
    watchOut: "Watch out",
    bigPicture: "Big picture",
    boundaries: "Boundaries",
  },
  /** Where a quote comes from: "README.md, lines 3 to 5". */
  quotedFrom: (path: string, lines: [number, number] | null): string =>
    lines == null ? `From ${path}` : lines[0] === lines[1] ? `From ${path}, line ${lines[0]}` : `From ${path}, lines ${lines[0]} to ${lines[1]}`,
  quoteCut: "(cut short)",
  /** A place link's accessible name: "Fly to core/src/lib.rs". */
  flyTo: (place: string): string => `Fly to ${place}`,
  purposesLabel: "What each part is for",
  repositoryRoot: "the repository",
  /** The tour offer. */
  start: (stops: number, minutes: number): string => `Show me around (${stops} stops, about ${minutes} minutes)`,
  skip: "Skip",
  returnTo: (stop: number, stops: number): string => `Return to the tour (stop ${stop} of ${stops})`,
  again: "Show me around again",
  /** The tour card. */
  tourLabel: "Tour",
  stopOf: (stop: number, stops: number): string => `Stop ${stop} of ${stops}`,
  stop: {
    city: "The city",
    frontDoor: "The front door",
    onePathThrough: "One path through",
    heart: "The heart",
    outsideWorld: "The outside world",
    whereNext: "Where to next",
  },
  /** The highlight set's label while a stop is lit: "Tour: The heart". */
  litLabel: (title: string): string => `Tour: ${title}`,
  back: "Back",
  next: "Next",
  finish: "Finish",
  explore: "Explore from here",
  close: "Close tour",
  handoff: {
    map: "Explore the map",
    code: "Show this file",
    readingOrder: "Reading order from here",
    blastRadius: "What depends on this",
    search: "Find something",
    timeline: "See how it grew",
    learningMode: "Turn on learning mode",
  },
};

/**
 * The Tools panel and its Blast radius tool (#449, SDD 6.5, usability ideas
 * 7.2). Repository text (names, paths) is never put in these strings as
 * HTML: the panel inserts it as text.
 */
export const exporting = {
  /** The group's accessible name. */
  group: "Export this list",
  forList: (label: string) => `Export · ${label}`,
  csv: "Export CSV",
  json: "Export JSON",
  /** Under a list: what the file holds. */
  note: "Saves the listed results with paths from the repository root to a place you choose.",
  list: "List to export",
  connections: "All connection groups",
  names: "Name matches",
  topic: "Topic matches",
  text: "Text matches",
  limited: "Only results returned to this panel can be saved.",
  saving: "Saving…",
  /** The list holds fewer files than the answer counts. */
  partial: (held: string, total: string): string => `The file will hold the first ${held} of ${total} files.`,
  saved: (rows: string, rowCount: number, path: string): string =>
    `Saved ${rows} ${rowCount === 1 ? "row" : "rows"} to ${path}.`,
  failed: "The list could not be saved.",
};

export const tools = {
  rail: "Tools",
  panel: "Tools",
  hint: "Questions about how this code depends on itself, answered from the connections Atlas found.",
  pick: "Tool",
  blast: "Blast radius",
  blastHint: "What depends on the selection, layer by layer: what may break if it changes.",
  noSelection: "Select a file, symbol or folder on the map to see what depends on it.",
  depth: "Depth",
  /** A depth option's accessible name. */
  depthName: (d: number): string => (d === 1 ? "1, direct dependants only" : `${d} layers`),
  possible: "Include Possible connections",
  possibleHint: "Possible connections are guesses: one of several candidates with the same name.",
  loading: "Following the connections…",
  failed: "The blast radius could not be found.",
  noRepository: "Open a repository to use the tools.",
  linksOff: "Connections are not found yet. The tools will answer once the connections are found.",
  linksUpdating: "Connections are being updated after a change on disk: this answer may be out of date.",
  /** Level 3 (decision 0039): "38 files in 3 districts depend on this". */
  summary: (files: string, filesCount: number, districts: string, districtsCount: number): string =>
    `${files} ${filesCount === 1 ? "file" : "files"} in ${districts} ${districtsCount === 1 ? "district" : "districts"} ${filesCount === 1 ? "depends" : "depend"} on this`,
  /** After the summary: how deep it looked. */
  within: (depth: number): string => (depth === 1 ? "directly" : `within ${depth} layers`),
  none: (depth: number): string =>
    depth === 1 ? "Nothing depends on this directly." : `Nothing depends on this, within ${depth} layers.`,
  grainFile: "Between files: every connection followed joins two files.",
  grainSymbol: "The first layer comes from this symbol's own references; later layers are between files.",
  staticAnalysis: "Found by static analysis, so some real dependants may be missing.",
  withPossible: "Possible connections included.",
  withoutPossible: "Possible connections left out.",
  onMap:
    "On the map, the selection is lit too, and the legend counts what is lit. Direct dependants are brightest and each deeper layer is dimmer.",
  perDepth: "By depth",
  depthRow: (d: number): string => (d === 1 ? "Direct" : `Depth ${d}`),
  perDistrict: "By district",
  files: "Files",
  /** A row's accessible name: fly to the file. */
  flyTo: (path: string): string => `Fly to ${path}`,
  /** Under a cut list: "Showing 200 of 4,180 files." */
  shown: (shown: string, total: string): string => `Showing ${shown} of ${total} files.`,
  /** Rust sends at most 100,000 rows: only those are lit. */
  partlyLit: (n: string): string => `Only the first ${n} files are lit on the map.`,
  /** The legend's label for what the tool lit. */
  label: (name: string, depth: number): string => blastLabel(name, depth),
  /** Level 1 (decision 0039): the search box's command, once it exists (story 05). */
  searchCommand: "Blast radius: what depends on the selection",
  /**
   * Level 2 (decision 0039): shown once at first contact by story 30's
   * mechanism; nothing shows it yet.
   */
  intro:
    "Blast radius lights everything that depends on the selection. Choose how many layers to follow; the brightest buildings depend on it directly.",
};

/** The search and command box, top centre (#466, SDD 10 and 17.1). */
export const search = {
  regionLabel: "Search",
  placeholder: "Search, or type a command",
  /** The shortcut hint on the closed box; the platform picks one. */
  shortcutMac: "⌘K",
  shortcutOther: "Ctrl K",
  inputLabel: "Search files, symbols and commands",
  listLabel: "Search results",
  /** Level 2 (decision 0039): one line of example queries, until the first search. */
  examples: "Try a file or symbol name, a path with /, or a command such as 2D, Fit or a lens.",
  /** Level 3: what the landmarks answer about this repository. */
  landmarksNote: "The files most of the code depends on: a good place to start.",
  group: {
    recent: "Recent searches",
    landmarks: "Landmarks",
    files: "Files",
    symbols: "Symbols",
    commands: "Commands",
  },
  /** The row that lists the rest of a group, e.g. "Show all: 14 more". */
  showAll: (n: number): string => `Show all: ${n} more`,
  /** Under a group the back end cut short. */
  moreThanSent: "More matches than shown: type more of the name.",
  searching: "Searching…",
  noMatches: "Nothing matches.",
  noRepository: "Open a repository to search it.",
  notReady: "Search is ready when the index is.",
  failed: "Search failed.",
  /** `route:`, `table:`, `env:` and `@` (SDD 10): a later milestone. */
  later: (prefix: string): string => `Searching with ${prefix} arrives with a later milestone.`,
  /** `text:` until its results are shown (story 06). */
  textLater: "Full-text results are not shown here yet.",
  /** The status line read out as the list changes. */
  count: (n: number): string => (n === 1 ? "1 result" : `${n} results`),
  kindSymbol: "Symbol",
  kindFile: "File",
  recentRow: "Search again",
  clearRecent: "Clear recent searches",
  cmd: {
    mode2d: "Switch to 2D",
    mode3d: "Switch to 3D",
    fitAll: "Fit everything",
    themeNight: "Theme: Night",
    themeBlueprint: "Theme: Blueprint",
    lens: (name: string): string => `Lens: ${name}`,
    openLenses: "Open the Lenses panel",
    failed: "The command did not run.",
    /** The command that loads a Custom lens file (#561). */
    customLens: "Load a custom lens (CSV or JSON)",
    customLensPath: (path: string): string => `Load custom lens file: ${path}`,
    /** Shown when the command is chosen with no file path typed. */
    customLensNeedsPath:
      "Type or paste the full path of the CSV or JSON file after a slash or ~/, then choose the command.",
    /** A SCIP index (#457): the row before a path is typed, and with one. */
    scipAsk: "Use a SCIP index (type scip and its path)",
    scipUse: (path: string): string => `Use SCIP index: ${path}`,
    scipForget: (file: string): string => `Stop using the SCIP index ${file}`,
  },
  commandFailed: "The command did not run.",
};
