// The introductions' state in this webview (#368): the rules of core.ts
// around the commands that keep the seen list in the cache folder. Each
// webview (overlay layout or one of the docked three) has its own; the list
// on disk is what they share.

import { createStore } from "zustand/vanilla";
import {
  INITIAL,
  arm,
  dismiss,
  loaded,
  reach,
  skipAll,
  type IntroState,
} from "./core.ts";

export interface IntroDeps {
  /** The ids already seen; rejects when the list cannot be read. */
  load(): Promise<readonly string[]>;
  /** Records ids as seen; a failure is only logged: the card has been shown. */
  mark(ids: readonly string[]): Promise<void>;
  /** True while something else on the page is teaching (the first-open tour). */
  blocked(): boolean;
  /** Every id there is, for "Skip all tips". */
  allIds: readonly string[];
}

export interface IntroStore extends IntroState {
  load(): void;
  arm(): void;
  /** The user reached the control or state of introduction `id`. */
  reach(id: string): void;
  dismiss(): void;
  skipAll(): void;
}

export function createIntroStore(deps: IntroDeps) {
  const record = (ids: readonly string[]) => {
    deps.mark(ids).catch((e: unknown) => console.warn("atlas: could not record the introduction", e));
  };
  return createStore<IntroStore>()((set, get) => ({
    ...INITIAL,
    load() {
      deps.load().then(
        (seen) => set((s) => loaded(s, seen)),
        (e: unknown) => {
          console.warn("atlas: could not read the introductions seen", e);
          set((s) => loaded(s, null));
        },
      );
    },
    arm: () => set((s) => arm(s)),
    reach(id) {
      const { state, show } = reach(get(), id, deps.blocked());
      if (!show) return;
      set(state);
      record([id]);
    },
    dismiss: () => set((s) => dismiss(s)),
    skipAll() {
      set((s) => skipAll(s, deps.allIds));
      record(deps.allIds);
    },
  }));
}
