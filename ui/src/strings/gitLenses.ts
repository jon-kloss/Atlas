// Text of the Git lenses and the time window (#558, SDD 9 and 17.3).
// Author names come from Rust as repository text and are inserted as text,
// never as HTML; e-mail addresses are never shown.

import type { TimeWindow } from "../api/client.ts";

export const gitLenses = {
  /** SDD 17.3 "Not a git repo". */
  needsGit: "Needs git history: this folder is not a Git repository, so every file shows 0.",
  /** History is not read (yet) in this session: every value is 0. */
  notRead: "Git history is not read yet: every file shows 0 until it is.",
  reading: "Reading the git history: values appear when it is read.",
  /** Blame is read after the commits; Owners and Knowledge risk wait for it. */
  blaming: (done: string, total: string) => `Reading who wrote each line: ${done} of ${total} files so far.`,
  failed: "The git history could not be read; the details are in the log.",
  /** SDD 17.3 "Shallow clone": how far back the data goes. */
  shallow: (date: string) => `History goes back to ${date} only (a shallow clone): older changes are not counted.`,
  /** The time window's name, for the control (#560) and the legend. */
  window: {
    days30: "Last 30 days",
    days90: "Last 90 days",
    days365: "Last 365 days",
    all: "All time",
  } satisfies Record<TimeWindow, string>,
  windowLabel: "Time window",
};

/**
 * Introductions of the Git lenses (decision 0039, three levels), kept here
 * until the shared introduction mechanism (M2 story 30) shows them. Level 1:
 * found in the Lenses panel with the other lenses. Level 2: choosing one is
 * a click; the legend explains colour and height, and for Churn the time
 * window beside it. Level 3: the question each answers about this
 * repository.
 */
export const gitLensIntro = {
  churn:
    "Where is work happening now? Bright towers had many commits in the time window; tall ones had many lines changed. Switch the window in the legend.",
  age:
    "Which parts are settled and which are new? Bright towers have not changed for a long time; tall ones were added long ago.",
  owners:
    "Who knows this code? Each colour is the person who wrote the most lines of a file today; height is how many people have changed it.",
  knowledgeRisk:
    "What would be hard to maintain if one person left? Orange towers were written mostly by one person; tall ones have many such lines.",
};
