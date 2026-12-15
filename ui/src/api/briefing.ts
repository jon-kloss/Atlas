// The first-open commands (#367; SDD 11.1, 11.2; decision 0040): the
// briefing with the six stops of the "Show me around" tour, and what the
// user has already seen of this repository's first open. Rust side:
// crates/atlas-app/src/api/briefing.rs and crates/atlas-api/src/briefing.rs.
//
// Kept free of enums and parameter properties so Node's test runner can load
// it (type stripping only).

import type { Briefing, FirstOpen } from "./bindings.ts";

export interface BriefingApi {
  /**
   * The briefing of the open repository: the rows (the short form first),
   * purpose lines, big-picture documents and the six tour stops. Computed
   * from the index at each call (it loads the graph: ask when something
   * changed, not on every save); `notFound` while the index is not ready.
   */
  getBriefing(): Promise<Briefing>;
  /** What the user has seen of this repository's first open (kept in the cache folder). */
  getFirstOpen(): Promise<FirstOpen>;
  /** Records what the user has seen of this repository's first open. */
  setFirstOpen(seen: FirstOpen): Promise<void>;
}

/** Forwards every first-open command to the backend `get` resolves to. */
export function briefingVia(get: () => Promise<BriefingApi>): BriefingApi {
  return {
    getBriefing: async () => (await get()).getBriefing(),
    getFirstOpen: async () => (await get()).getFirstOpen(),
    setFirstOpen: async (seen) => (await get()).setFirstOpen(seen),
  };
}

/** The media type of the `bytes` frame `get_briefing` answers with (Rust's `BRIEFING_MEDIA_TYPE`). */
export const BRIEFING_MEDIA_TYPE = "application/vnd.atlas.briefing+json";

/** The briefing in a decoded `bytes` frame, or why it is not one. */
export function briefingOf(mediaType: string, payload: Uint8Array): { ok: true; value: Briefing } | { ok: false; error: string } {
  if (mediaType !== BRIEFING_MEDIA_TYPE) return { ok: false, error: `expected ${BRIEFING_MEDIA_TYPE}, got ${mediaType}` };
  try {
    const value = JSON.parse(new TextDecoder().decode(payload)) as Briefing;
    if (typeof value !== "object" || value === null || !Array.isArray(value.rows) || !Array.isArray(value.tour)) {
      return { ok: false, error: "not a briefing" };
    }
    return { ok: true, value };
  } catch (e) {
    return { ok: false, error: String(e) };
  }
}
