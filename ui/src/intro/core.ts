// The rules of the introductions (#368, decision 0039), with no browser and
// no React so Node can test them:
//  - none before the user has done something (`armed`);
//  - at most one on screen (`showing`), and none while another first-open
//    card, the tour, is open (`blocked`);
//  - each one once: marked seen when it is shown, so closing the app with
//    the card open does not bring it back;
//  - one that is reached while another shows, or before the seen list is
//    read, is not queued: it comes again the next time its control is reached.

export interface IntroState {
  /** The user has pressed a key or a pointer button. */
  armed: boolean;
  /** The seen list was read (or could not be: then nothing is shown). */
  loaded: boolean;
  /** The seen list could not be read: show nothing rather than repeat. */
  unavailable: boolean;
  seen: ReadonlySet<string>;
  showing: string | null;
}

export const INITIAL: IntroState = { armed: false, loaded: false, unavailable: false, seen: new Set(), showing: null };

export type Outcome = { state: IntroState; show: boolean };

/** Whether introduction `id` may be shown now. */
export function mayShow(s: IntroState, id: string, blocked: boolean): boolean {
  return s.armed && s.loaded && !s.unavailable && !blocked && s.showing == null && !s.seen.has(id);
}

/** The user reached `id`'s control or state. */
export function reach(s: IntroState, id: string, blocked: boolean): Outcome {
  if (!mayShow(s, id, blocked)) return { state: s, show: false };
  return { state: { ...s, showing: id, seen: new Set(s.seen).add(id) }, show: true };
}

export const dismiss = (s: IntroState): IntroState => (s.showing == null ? s : { ...s, showing: null });

/** Marks `ids` seen and closes the card. */
export const skipAll = (s: IntroState, ids: readonly string[]): IntroState => ({
  ...s,
  showing: null,
  seen: new Set([...s.seen, ...ids]),
});

export const arm = (s: IntroState): IntroState => (s.armed ? s : { ...s, armed: true });

export const loaded = (s: IntroState, seen: readonly string[] | null): IntroState => ({
  ...s,
  loaded: true,
  unavailable: seen == null,
  seen: new Set([...s.seen, ...(seen ?? [])]),
});
