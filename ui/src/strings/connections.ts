/** More text for the Connections tab (#506). Repository text is inserted as text. */
export const connectionsTogetherStrings = {
  /** The heading of the files that change with the selection; it has no direction. */
  together: "Changes together with",
  /** The count under that heading: files committed together are counted in commits, not references. */
  togetherTimes: (n: string, count: number): string => `changed together ${n} ${count === 1 ? "time" : "times"}`,
};
