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
