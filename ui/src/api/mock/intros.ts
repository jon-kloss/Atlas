// The mock's introductions seen list (#368). Every introduction counts as
// seen unless the page is opened with `intros=on` in its address, so the
// other tests and screenshots run with no card on screen; then none is.

import { INTRO_IDS } from "../../intro/registry.ts";
import type { IntrosApi } from "../intros.ts";

export function createMockIntros(search: string = globalThis.location?.search ?? ""): IntrosApi {
  const on = new URLSearchParams(search).get("intros") === "on";
  const seen = new Set<string>(on ? [] : INTRO_IDS);
  return {
    async getIntrosSeen() {
      return [...seen];
    },
    async markIntrosSeen(ids) {
      for (const id of ids) seen.add(id);
      // What a test reads back.
      (globalThis as { __atlasIntrosSeen?: string[] }).__atlasIntrosSeen = [...seen];
    },
  };
}
