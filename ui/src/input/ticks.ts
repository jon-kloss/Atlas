// The synthetic generator's pacing, recorded for the input bench's
// diagnostics (#50). No Tauri import, so it is tested under Node.

/** One generator tick: how far behind schedule it was (ms) and how many events it dispatched. */
export type Tick = [number, number];

/** Lag of the next event (index `next`) behind its scheduled time at `elapsedMs`, ms; never negative. */
export function tickLag(elapsedMs: number, next: number, rateHz: number): number {
  return Math.max(0, elapsedMs - (next * 1000) / rateHz);
}
