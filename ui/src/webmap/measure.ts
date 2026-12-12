// Pure helpers for the web map benchmark (#16). No DOM access here.

/** One measured frame of the path. */
export interface FrameSample {
  /** requestAnimationFrame time of this frame to that of the next, ms. */
  interval_ms: number;
  /** The whole `frame()` call in WebAssembly, timed by the page, ms. */
  cpu_ms: number;
  /** The same call timed inside WebAssembly, ms. */
  wasm_frame_ms: number;
  select_ms: number;
  encode_ms: number;
  /** Map pass GPU time from timestamp queries, when available. */
  gpu_ms: number | null;
  instances: number;
  plate_instances: number;
  draw_calls: number;
}

/** What `WebMap.frame()` returns. */
export interface FrameStats {
  instances: number;
  plate_instances: number;
  draw_calls: number;
  select_ms: number;
  encode_ms: number;
  frame_ms: number;
  frame_number: number;
  skipped: string | null;
}

/** Run settings handed to the page by the shell, or read from the URL. */
export interface WebmapConfig {
  bench: boolean;
  buildings: number;
  seed: string;
  frames: number;
  width: number;
  height: number;
  /** high, hdr, msaa or low; empty is the renderer's default (#228). */
  quality: string;
}

export const DEFAULT_CONFIG: WebmapConfig = {
  bench: false,
  buildings: 1_000_000,
  seed: "",
  frames: 3_600,
  width: 2560,
  height: 1440,
  quality: "",
};

function positiveInt(value: unknown, fallback: number): number {
  const n = typeof value === "string" ? Number(value) : value;
  return typeof n === "number" && Number.isInteger(n) && n > 0 ? n : fallback;
}

/** Merges a partial config (from the shell or the URL) over the defaults. */
export function resolveConfig(raw: Record<string, unknown> | undefined): WebmapConfig {
  const r = raw ?? {};
  return {
    bench: r.bench === true || r.bench === "1" || r.bench === "true",
    buildings: positiveInt(r.buildings, DEFAULT_CONFIG.buildings),
    seed: typeof r.seed === "string" ? r.seed : DEFAULT_CONFIG.seed,
    frames: positiveInt(r.frames, DEFAULT_CONFIG.frames),
    width: positiveInt(r.width, DEFAULT_CONFIG.width),
    height: positiveInt(r.height, DEFAULT_CONFIG.height),
    quality: typeof r.quality === "string" ? r.quality : DEFAULT_CONFIG.quality,
  };
}

/** Smallest positive step of `now()` seen while spinning for `spinMs`. */
export function timerResolution(now: () => number, spinMs = 50): number {
  const start = now();
  let last = start;
  let best = Number.POSITIVE_INFINITY;
  while (last - start < spinMs) {
    const t = now();
    if (t > last) {
      best = Math.min(best, t - last);
      last = t;
    }
  }
  return Number.isFinite(best) ? best : 0;
}

/** Frames whose interval is above `limitMs`. */
export function countAbove(samples: FrameSample[], limitMs: number): number {
  return samples.filter((s) => s.interval_ms > limitMs).length;
}

/** Pairs `[frame_number, ms, ...]` from `take_gpu_times()` into a map. */
export function addGpuTimes(into: Map<number, number>, flat: ArrayLike<number>): void {
  for (let i = 0; i + 1 < flat.length; i += 2) {
    into.set(flat[i], flat[i + 1]);
  }
}
