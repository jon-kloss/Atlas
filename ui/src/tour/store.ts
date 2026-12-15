// The tour's state in this webview (#367): where the tour stands and what
// the user has seen of the first open. Interface-only state, kept out of
// the shared store (state/store.ts): the tour lives in the inspector's
// webview and talks to Rust only through commands.

import { createStore } from "zustand/vanilla";
import type { Briefing, FirstOpen } from "../api/bindings.ts";
import { TOUR_OFF, type TourState } from "./tour.ts";

export interface TourStore {
  tour: TourState;
  /** What the user has seen of the open repository's first open; null until read. */
  seen: FirstOpen | null;
  /** The last briefing read for the repository; kept when a refresh fails. */
  briefing: Briefing | null;
  /** The repository the state belongs to, by its folder (`rootLabel`). */
  repo: string | null;
  /**
   * Set when the control the keyboard was on went away (the tour card closed,
   * an offer was used): the next offer (or, over a selection, the return bar) to appear takes the
   * focus and clears it, so focus never drops to the page body (#578).
   */
  wantFocus: "offer" | "bar" | null;
}

export const createTourStore = () => createStore<TourStore>()(() => ({ tour: TOUR_OFF, seen: null, briefing: null, repo: null, wantFocus: null }));

export const tourStore = createTourStore();
