// Text of the History tab (#503, SDD 17.1). Names and paths are repository
// text: the tab inserts them as text, never as HTML, and never builds them
// into these strings as markup. Author names are personal data: the tab shows
// them on screen and nowhere else.

export const historyStrings = {
  tab: "History",
  /**
   * Levels 1 and 2 of decision 0039, shown once at first contact by story 30:
   * what the tab is for and how to use it. Nothing shows it until then.
   */
  intro: "How this code changed over time, and who wrote it. Click a file in a list to select it.",
  regionLabel: "History",
  loading: "Loading history",
  failed: "Could not load the history.",
  /** The history is still being read after the city was shown. */
  reading: "Atlas is still reading the git history of this repository.",
  noGit: "This folder has no git history to read.",
  readFailed: "Reading the git history failed.",
  off: "History is not read in this session.",
  notForKind: "History is shown for files, symbols and the groups that hold them.",
  none: "Git has no history for this one yet. It may be new, or not committed.",
  /** The history is shallow or partial (SDD 17.3). */
  shallow: (date: string): string => `History goes back to ${date} only, so the first commit and the counts are partial.`,
  /** Blame is still being read: authors are counted by commits. */
  blaming: "Lines per author are still being counted. Authors are counted by commits for now.",
  /** Level 3 of decision 0039: what the numbers say about this repository. */
  summaryFile: (changes: string, count: number, since: string): string =>
    `Changed ${changes} ${count === 1 ? "time" : "times"} since ${since}.`,
  summaryContainer: (changes: string, count: number, files: string, fileCount: number, since: string): string =>
    `${changes} ${count === 1 ? "change" : "changes"} across ${files} ${fileCount === 1 ? "file" : "files"} since ${since}.`,
  topAuthor: (name: string, share: string, basis: "lines" | "commits"): string =>
    `Mostly ${name}, ${share} of its ${basis}.`,
  bus: "One person wrote nearly all of it.",
  facts: {
    commits: "Commits",
    changes: "Changes",
    files: "Files with history",
    first: "First commit",
    last: "Last change",
    authors: "Authors",
  },
  authorsHeading: "Who wrote it",
  authorsByLines: "Share of the lines that are still in the file.",
  authorsByCommits: "Share of the commits.",
  authorsMore: (more: string): string => `and ${more} more`,
  authorRow: (name: string, share: string, count: string, basis: "lines" | "commits"): string =>
    `${name}, ${share}, ${count} ${basis}`,
  linesOf: (n: string, count: number): string => `${n} ${count === 1 ? "line" : "lines"}`,
  commitsOf: (n: string, count: number): string => `${n} ${count === 1 ? "commit" : "commits"}`,
  togetherHeading: "Usually changed together with",
  togetherHint: "Files that were in the same commits as this one. Share: how many of this file's commits also changed that file.",
  togetherNone: "No file changes together with this one often enough to list.",
  togetherMore: (more: string): string => `and ${more} more`,
  togetherRow: (path: string, share: string, count: string): string => `${path}, ${share} of the commits, ${count}`,
  busiestHeading: "Changed most",
  busiestHint: "The files below this with the most commits. Share: their part of all its changes.",
  open: "Select this file",
  selectFailed: "Could not select that file.",
  /** Shown when a symbol is selected: the answer is for its file. */
  ofFile: "History of the file this symbol is in.",
  stale: "Updating history",
};
