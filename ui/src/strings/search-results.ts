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
  keptNothing: "Nothing to keep: no results.",
  /** Read out after Shift+Enter. */
  kept: (n: number): string => (n === 1 ? "Kept 1 result lit on the map." : `Kept ${n} results lit on the map.`),
};
