// The synthetic generator's pacing, recorded for the input bench's
// diagnostics (#50). No Tauri import, so it is tested under Node.

/** One generator tick: how far behind schedule it was (ms) and how many events it dispatched. */
export type Tick = [number, number];

/** Lag of the next event (index `next`) behind its scheduled time at `elapsedMs`, ms; never negative. */
export function tickLag(elapsedMs: number, next: number, rateHz: number): number {
  return Math.max(0, elapsedMs - (next * 1000) / rateHz);
}

/** What one generator tick does: events to dispatch now, slots dropped, the next slot. */
export interface Paced {
  dispatch: number;
  dropped: number;
  slot: number;
}

/**
 * One tick of the synthetic generator. Event slots are spaced at `rateHz`;
 * `slot` is the first slot not yet used, `sent` the events dispatched so far.
 * Catching up (the default) dispatches every overdue slot at once. Without
 * catching up (#50, diagnostic) at most one event goes out per tick and the
 * other overdue slots are dropped and counted, so the run still dispatches
 * `total` events, just later.
 */
export function pace(
  elapsedMs: number,
  slot: number,
  sent: number,
  total: number,
  rateHz: number,
  catchUp: boolean,
): Paced {
  const due = Math.floor((elapsedMs * rateHz) / 1000) + 1;
  if (catchUp) {
    const upTo = Math.min(total, due);
    return { dispatch: Math.max(0, upTo - sent), dropped: 0, slot: Math.max(slot, upTo) };
  }
  if (due <= slot || sent >= total) return { dispatch: 0, dropped: 0, slot };
  return { dispatch: 1, dropped: due - slot - 1, slot: due };
}
