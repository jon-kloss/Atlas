// Text of the legend's time-window control and the top list (#560, story 17,
// SDD 9). Repository text (paths) is inserted as text, never as markup.

export const windowControl = {
  label: "Time window",
  /** The group's accessible name. */
  group: "Time window for this lens",
  /** The four choices, in order. */
  days30: "30 days",
  days90: "90 days",
  days365: "1 year",
  all: "All time",
  /** Introduction (decision 0039, level 2); nothing shows it until story 30. */
  firstContact: "Choose how far back the colours look. The map changes as you choose.",
};

export const topList = {
  /** "Top 20 by Size" under the briefing. */
  title: (n: number, lens: string): string => `Top ${n} by ${lens}`,
  label: (lens: string): string => `The highest ranked files for the ${lens} lens`,
  /** Level 3: the question the list answers. */
  question: "Which files stand out for this lens? Choose one to fly to it.",
};
