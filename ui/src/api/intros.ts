// The feature introductions' seen list (#368, decision 0039). Rust side:
// crates/atlas-app/src/api/intros.rs. Kept free of enums and parameter
// properties so Node's test runner can load it (type stripping only).

export interface IntrosApi {
  /** The ids of the introductions the user has already seen (kept per user in the cache folder). */
  getIntrosSeen(): Promise<string[]>;
  /** Records introductions as seen. Ids are lower case letters, digits, `.`, `-` and `_`. */
  markIntrosSeen(ids: string[]): Promise<void>;
}

/** Forwards both commands to the backend `get` resolves to. */
export function introsVia(get: () => Promise<IntrosApi>): IntrosApi {
  return {
    getIntrosSeen: async () => (await get()).getIntrosSeen(),
    markIntrosSeen: async (ids) => (await get()).markIntrosSeen(ids),
  };
}
