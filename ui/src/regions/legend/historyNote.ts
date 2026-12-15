// The legend's note for a Git lens (#558, SDD 17.3): "needs git history"
// outside a Git repository, progress while the history or blame is read,
// and how far back a shallow clone goes. Pure: the tests call it directly.

import type { GitState, History, LensInfo } from "../../api/client.ts";
import { gitLenses } from "../../strings/gitLenses.ts";

const number = new Intl.NumberFormat("en-US");

/** The date of `seconds` since 1970, as YYYY-MM-DD in UTC. */
export function historyDate(seconds: number): string {
  return new Date(seconds * 1000).toISOString().slice(0, 10);
}

/**
 * What the legend says under a lens that reads the git history, or null:
 * the lens reads none, or its values are whole.
 */
export function historyNote(lens: LensInfo, history: History | undefined, git: GitState | null): string | null {
  if (lens.history === "none" || history == null) return null;
  if (git === "none" || history.phase === "noGit") return gitLenses.needsGit;
  switch (history.phase) {
    case "failed":
      return gitLenses.failed;
    case "off":
      return gitLenses.notRead;
    case "reading":
      return gitLenses.reading;
    case "blaming":
      if (lens.history === "blame") {
        return gitLenses.blaming(number.format(history.blameDone), number.format(history.blameTotal));
      }
      break;
    case "ready":
      break;
  }
  if (!history.complete && history.oldestTime != null) return gitLenses.shallow(historyDate(history.oldestTime));
  return null;
}
