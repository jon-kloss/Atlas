// The page clock, its resolution, and round trips to the shell's clock. The
// offset arithmetic is done in Rust (atlas-bench, suites/input.rs); the
// page only collects raw samples.

import { invoke } from "@tauri-apps/api/core";

/** Page clock, ms since the Unix epoch, as precise as the webview allows. */
export function now(): number {
  return performance.timeOrigin + performance.now();
}

/**
 * Smallest non-zero step of `performance.now()` seen in a short busy loop:
 * 1 ms on WebKit without cross-origin isolation, 0.02 ms with it; 0.1 ms
 * on WebView2, 0.005 ms isolated.
 */
export function timerStep(budgetMs = 30): number {
  const start = performance.now();
  let last = start;
  let step = Infinity;
  for (let i = 0; i < 5_000_000; i++) {
    const t = performance.now();
    if (t !== last) {
      step = Math.min(step, t - last);
      last = t;
    }
    if (t - start > budgetMs) break;
  }
  // No tick seen: unknown. Sent as null, so the shell gives no verdict.
  return Number.isFinite(step) ? step : NaN;
}

/** `[t0, tRust, t3]`: page before, shell, page after. */
export type ClockSample = [number, number, number];

export async function clockSample(): Promise<ClockSample> {
  const t0 = now();
  const tRust = await invoke<number>("input_clock");
  const t3 = now();
  return [t0, tRust, t3];
}

/** Several round trips in a row; the shell keeps the fastest per window. */
export async function clockBurst(out: ClockSample[], n = 8): Promise<void> {
  for (let i = 0; i < n; i++) {
    out.push(await clockSample());
  }
}
