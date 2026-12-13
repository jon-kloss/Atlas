// `atlas-app --bench input`, page side: a real-input period, then a
// synthetic burst dispatched through the same DOM handlers, then the raw
// numbers go to the shell, which computes and writes the report.

import { invoke } from "@tauri-apps/api/core";
import { clockBurst, timerStep, type ClockSample } from "./clock.ts";
import { SendStats, type Forwarder } from "./forwarder.ts";
import type { TransportName } from "./message.ts";
import type { BenchConfig } from "./transport.ts";
import { pace, tickLag, type Tick } from "./ticks.ts";
import { runAttempts, waitUntil } from "./ready.ts";

export interface BenchHooks {
  surface: HTMLElement;
  status: (text: string) => void;
  cancelled: () => boolean;
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** How the synthetic burst cycles: pointer move, wheel, key, in turn. */
export function syntheticEvent(i: number, width: number, height: number): Event {
  const turn = Math.floor(i / 3);
  switch (i % 3) {
    case 0:
      return new PointerEvent("pointermove", {
        clientX: (turn * 37) % Math.max(1, width),
        clientY: (turn * 23) % Math.max(1, height),
        pointerId: 1,
        pointerType: "mouse",
        bubbles: true,
      });
    case 1:
      // Alternating, so the zoom comes back where it was. A sixteenth of a
      // line is the same one pixel the bench always sent (the forwarder's
      // 16 px per line), and lines read as a mouse wheel, so the bench
      // still zooms rather than panning as a trackpad would (#133).
      return new WheelEvent("wheel", {
        deltaY: turn % 2 === 0 ? 1 / 16 : -1 / 16,
        deltaMode: WheelEvent.DOM_DELTA_LINE,
        clientX: width / 2,
        clientY: height / 2,
        bubbles: true,
        cancelable: true,
      });
    default: {
      // Down and up pairs, left then right, so the camera stays put.
      const key = Math.floor(turn / 2) % 2 === 0 ? "ArrowLeft" : "ArrowRight";
      return new KeyboardEvent(turn % 2 === 0 ? "keydown" : "keyup", {
        key,
        code: key,
        bubbles: true,
      });
    }
  }
}

/** Generator pacing facts sent with the results (#50). */
interface Pacing {
  ticks: Tick[];
  dropped: number;
}

async function synthetic(cfg: BenchConfig, hooks: BenchHooks, pacing: Pacing): Promise<void> {
  const total = 3 * cfg.syntheticPerKind;
  const catchUp = !cfg.noCatchUp;
  const start = performance.now();
  let i = 0;
  let slot = 0;
  let shown = 0;
  while (i < total && !hooks.cancelled()) {
    const elapsed = performance.now() - start;
    // Informational (#50): how late this tick is and how much it sends.
    const lag = tickLag(elapsed, slot, cfg.rateHz);
    const p = pace(elapsed, slot, i, total, cfg.rateHz, catchUp);
    slot = p.slot;
    pacing.dropped += p.dropped;
    pacing.ticks.push([lag, p.dispatch]);
    const due = i + p.dispatch;
    while (i < due) {
      const e = syntheticEvent(i, window.innerWidth, window.innerHeight);
      // Keys go where real keys go: to the document, seen by the window.
      (e instanceof KeyboardEvent ? document.body : hooks.surface).dispatchEvent(e);
      i++;
    }
    if (performance.now() - shown > 250) {
      shown = performance.now();
      hooks.status(`Synthetic burst: ${i} of ${total} events`);
    }
    await sleep(1);
  }
}

/** Most measurement attempts per transport before the bench gives up (#50). */
const MAX_ATTEMPTS = 3;

/** Runs one transport's share; reloads the page for the next one. */
export async function runBench(
  cfg: BenchConfig,
  transport: TransportName,
  fwd: Forwarder,
  hooks: BenchHooks,
): Promise<void> {
  const step = timerStep();
  const label = `Input benchmark, transport ${transport} (${cfg.index + 1} of ${cfg.count})`;
  const timeoutMs = cfg.readyTimeoutMs ?? 20_000;
  const abort = async (why: string) => {
    hooks.status(`${label}: ${why}; the benchmark stops without a report.`);
    await invoke("input_bench_abort", { reason: `transport ${transport}: ${why}` });
  };
  // A measurement counts only if the window stayed visible throughout (#50):
  // a hidden or covered window skips frames and throttles this page. A
  // disturbed attempt is discarded and the transport measured again.
  const outcome = await runAttempts(MAX_ATTEMPTS, async (attempt) => {
    hooks.status(
      attempt === 1
        ? `${label}: waiting for the Atlas window to be in front and visible`
        : `${label}: the window was hidden or covered; measuring again (attempt ${attempt} of ${MAX_ATTEMPTS}). Keep the Atlas window in front, hands off`,
    );
    // The first attempt follows a page load, which already raised the window.
    if (attempt > 1) await invoke("input_bench_focus").catch(() => {});
    const visible = await waitUntil(
      async () =>
        document.visibilityState === "visible" && (await invoke<boolean>("input_window_ready")),
      timeoutMs,
      100,
    );
    if (!visible) return "not-visible";
    const result = await measure(cfg, label, fwd, hooks);
    if (result === null) return "cancelled";
    if (result === "disturbed") return "retry";
    if (result === "stuck") return "stuck";
    return result;
  });
  if (outcome.kind === "cancelled" || hooks.cancelled()) return;
  if (outcome.kind === "not-visible") {
    await abort(
      `the window and page were not visible within ${timeoutMs / 1000} s (bring the Atlas window to the front)`,
    );
    return;
  }
  if (outcome.kind === "stuck") {
    await abort("events of a discarded attempt were still unanswered after 10 s");
    return;
  }
  if (outcome.kind === "exhausted") {
    await abort(
      `the window was hidden or covered during each of ${MAX_ATTEMPTS} attempts (keep it in front, hands off)`,
    );
    return;
  }
  const m = outcome.value;
  hooks.status(`${label}: sending results`);
  const group = <T,>(map: Map<string, T>) =>
    [...map].map(([k, values]) => {
      const [kind, source] = k.split(".");
      return { kind, source, values };
    });
  const part = {
    transport,
    timerStepMs: step,
    crossOriginIsolated: self.crossOriginIsolated,
    clock: m.clock,
    rtt: group(m.stats.rtt),
    sent: group(m.stats.sent),
    realSecs: cfg.realSecs,
    generator: m.pacing.ticks,
    droppedSlots: m.pacing.dropped,
    restarts: outcome.restarts,
  };
  const reply = await invoke<{ done: boolean }>("input_bench_part", { part });
  if (reply.done) {
    hooks.status("Input benchmark finished; the shell writes the report and closes.");
  } else {
    location.reload();
  }
}

/** One measurement's page-side data. */
interface Measured {
  stats: SendStats;
  clock: ClockSample[];
  pacing: Pacing;
}

/**
 * One measurement attempt. The shell drops what it logged before `begin`;
 * the page counts from there. Returns `"disturbed"` when the page went
 * hidden, or the shell drew a frame the system could not show (covered,
 * minimised) at any time during it (checked once at the end, so the check
 * adds no load on the main thread while events are measured); `"stuck"`
 * when a discarded attempt's events did not drain; `null` when cancelled.
 */
async function measure(
  cfg: BenchConfig,
  label: string,
  fwd: Forwarder,
  hooks: BenchHooks,
): Promise<Measured | "disturbed" | "stuck" | null> {
  await invoke("input_bench_begin");
  const stats = new SendStats();
  fwd.stats = stats;
  const clock: ClockSample[] = [];
  const pacing: Pacing = { ticks: [], dropped: 0 };
  let disturbed = document.visibilityState !== "visible";
  const onVisibility = () => {
    if (document.visibilityState !== "visible") disturbed = true;
  };
  document.addEventListener("visibilitychange", onVisibility);
  const checkShell = async () => {
    try {
      if (!(await invoke<boolean>("input_measurement_clean"))) disturbed = true;
    } catch {
      // No answer: the attempt cannot be shown to be clean.
      disturbed = true;
    }
  };
  const stop = () => hooks.cancelled() || disturbed;
  const attemptHooks: BenchHooks = { ...hooks, cancelled: stop };
  let busy = false;
  const timer = setInterval(() => {
    if (busy) return;
    busy = true;
    clockBurst(clock)
      .catch(() => {})
      .finally(() => {
        busy = false;
      });
  }, 1000);
  try {
    await clockBurst(clock);
    for (let s = cfg.realSecs; s > 0 && !stop(); s--) {
      hooks.status(
        `${label}: move the mouse, drag with each button, scroll and press keys (arrows, W A S D, + -, Q E, R F) for ${s} s more`,
      );
      await sleep(1000);
    }
    if (!stop()) {
      hooks.status(`${label}: synthetic burst starting, hands off`);
      await synthetic(cfg, attemptHooks, pacing);
    }
    const deadline = performance.now() + 10_000;
    while (fwd.pending > 0 && performance.now() < deadline) await sleep(10);
    await checkShell();
  } finally {
    clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisibility);
  }
  while (busy) await sleep(10);
  if (hooks.cancelled()) return null;
  if (disturbed) {
    // Nothing of this attempt is kept. Its events must all be answered
    // before the next attempt begins, or late ones would land in its log.
    fwd.stats = null;
    if (fwd.pending > 0) return "stuck";
    return "disturbed";
  }
  await clockBurst(clock);
  return { stats, clock, pacing };
}
