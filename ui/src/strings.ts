// Every visible string of the web layer (#136; the first story to add them
// sets the layout, later ones add their own blocks). Strings that take a
// value are functions, so a count and its noun stay together. Repository text
// (paths, names, messages from the index) is never put in here: components
// insert it as text.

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
  // The parse-problem list.
  problemsTitle: "Parse problems",
  problemsClose: "Close",
  problemsLoading: "Loading the list",
  problemsFailed: "Could not load the list.",
  problemsMore: (shown: string, total: string) => `Showing the first ${shown} of ${total}`,
  problemReason: "syntax errors",
  problemRowLabel: (path: string) => `Go to ${path}`,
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
  shapes: "Shapes",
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
