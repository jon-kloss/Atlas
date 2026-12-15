/**
 * The focus (#536, SDD 6.5): a selection lights what it uses and what uses
 * it, and dims the rest. Repository text (the selection's name) is inserted
 * as text, never as markup.
 */
export const focusStrings = {
  /** The first-contact line (decision 0039, level 2); story 30 shows it. */
  intro: "Lit: what this uses and what uses it",
  /** "Lit: what this uses (3 files) and what uses it (1 file)". */
  lit: (uses: string, usesCount: number, usedBy: string, usedByCount: number): string =>
    `Lit: what this uses (${uses} ${usesCount === 1 ? "file" : "files"}) and what uses it (${usedBy} ${
      usedByCount === 1 ? "file" : "files"
    })`,
  dimmed: "Dimmed: everything else",
  /** Over 150 ribbons: the weaker ones are grouped (SDD 6.3). */
  grouped: "Weaker connections are grouped by district",
  /** A symbol's file stands in until its own connections are read. */
  fileGrain: "Shown for its file until the symbol's own connections are read",
  /** The toggle for Possible connections (SDD 6.2). */
  possible: "Possible",
  possibleHint: "Include Possible connections (guesses, drawn dashed)",
  clear: "Clear",
  /** The Clear button's accessible name; starts with its visible text. */
  clearLabel: "Clear focus",
};
