/** Interface text of the search box's text and topic results (#485, decisions 0038 and 0039). */
export const searchResults = {
  /** Level 2 (decision 0039): one more line of example queries, until the first search. */
  examples: "Or type text: and some words to search inside files, or a plain word such as database to find files about it.",
  /** Level 3: what the three groups of a topic answer mean. */
  topicNote: "Strong, Likely and Mentioned say how sure each match is. Each row says why it matched.",
  /** Level 3: what Shift+Enter does, under the lists. */
  keepHint: "Shift+Enter keeps these results lit on the map.",
  group: {
    text: "Text",
    strong: "Strong matches",
    likely: "Likely matches",
    mentioned: "Mentioned",
  },
  /** `text:` with nothing after it yet. */
  textEmpty: "Type words after text: to search inside files. Double quotes make a phrase.",
  topicSearching: "Looking for related files…",
  /** Evidence that could not be used, from the back end's notes, shown as given. */
  notesLabel: "Not everything was searched",
  /** The text index is not there yet (the question the answer's `notFound` stands for). */
  textNotReady: "Text search is ready when the text index is. Names and topics still work.",
  /** Kind chips: which sort of text, which strength. */
  chipsLabel: "Show",
  chip: {
    ident: "Code",
    comment: "Comments",
    string: "Strings",
    strong: "Strong",
    likely: "Likely",
    mentioned: "Mentioned",
  },
  /** A row's line number, "line 12". */
  line: (n: number): string => `line ${n}`,
  /** After a reason seen in several places of the file, "×3". */
  places: (n: number): string => `×${n.toLocaleString("en")}`,
  /** The same for screen readers. */
  placesLabel: (n: number): string => `in ${n.toLocaleString("en")} places`,
  moreReasons: (n: number): string => (n === 1 ? "1 more reason" : `${n} more reasons`),
  moreLines: (n: number): string => (n === 1 ? "1 more line" : `${n} more lines`),
  /** Under a topic group when the answer is a known topic, e.g. "Topic: Database". */
  topicTitle: (topic: string): string => `Topic: ${topic}`,
  /** The label the legend shows for what was kept ("database (topic)"). Repository text may be in the query. */
  label: {
    topic: (query: string): string => `${query} (topic)`,
    text: (query: string): string => `${query} (text)`,
    names: (query: string): string => `${query} (names)`,
  },
  /** Pressed strength chips with nothing listed (#521); `kinds` is "Mentioned" or "Likely or Mentioned". */
  chipEmpty: (kinds: string): string => `No ${kinds} matches.`,
  chipCut: (kinds: string, n: number): string =>
    `${n.toLocaleString("en")} ${kinds} ${n === 1 ? "match is" : "matches are"} not listed: the strongest matches come first. Type a more exact word.`,
  keptNothing: "Nothing to keep: no results.",
  /**
   * Read out after Shift+Enter (#521): the files lit, the number the
   * legend gives, not the rows listed.
   */
  kept: (n: number): string => (n === 1 ? "Kept 1 file lit on the map." : `Kept ${n.toLocaleString("en")} files lit on the map.`),
  /**
   * The status line (#521): how many matches the back end found, not rows
   * listed; `capped` when there may be more than it counted.
   */
  matches: (n: number, capped: boolean): string => {
    const shown = n.toLocaleString("en");
    if (capped) return `More than ${shown} results`;
    return n === 1 ? "1 result" : `${shown} results`;
  },
  /** A plain word that is not a topic: its own words were searched. Repository text may be in it. */
  notATopic: (word: string): string => `"${word}" is not a topic: files that use the word.`,
  /** The docked rail's line for the kept set (#521); the legend is in another webview. */
  keptRail: {
    region: "Kept search results",
    lit: (n: number): string => (n === 1 ? "1 file lit" : `${n.toLocaleString("en")} files lit`),
    clear: "Clear",
    clearLabel: "Clear the kept search results",
  },
  /** A result row's name for screen readers (#521): its parts, with separators. */
  rowLabel: (parts: readonly (string | null | undefined)[]): string => parts.filter((p) => p != null && p !== "").join(", "),
  /** A matched line in a row's screen-reader name, "line 12: let x = 1;". */
  lineLabel: (n: number, text: string): string => `line ${n}: ${text.trim()}`,
};
