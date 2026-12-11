// `atlas-app --bench input`, page side: a real-input period, then a
// synthetic burst dispatched through the same DOM handlers, then the raw
// numbers go to the shell, which computes and writes the report.

import { invoke } from "@tauri-apps/api/core";
import { clockBurst, timerStep, type ClockSample } from "./clock.ts";
import { SendStats, type Forwarder } from "./forwarder.ts";
import type { TransportName } from "./message.ts";
import type { BenchConfig } from "./transport.ts";
import { pace, tickLag, type Tick } from "./ticks.ts";
import { waitUntil } from "./ready.ts";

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
      // Alternating, so the zoom comes back where it was.
      return new WheelEvent("wheel", {
        deltaY: turn % 2 === 0 ? 1 : -1,
        deltaMode: WheelEvent.DOM_DELTA_PIXEL,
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

/** Runs one transport's share; reloads the page for the next one. */
export async function runBench(
  cfg: BenchConfig,
  transport: TransportName,
  fwd: Forwarder,
  hooks: BenchHooks,
): Promise<void> {
  const stats = new SendStats();
  const step = timerStep();
  const clock: ClockSample[] = [];
  const label = `Input benchmark, transport ${transport} (${cfg.index + 1} of ${cfg.count})`;
  // Measure only while the window is visible (#50): a hidden or covered
  // window skips frames and throttles this page, so its numbers would not
  // show the shell in use.
  hooks.status(`${label}: waiting for the Atlas window to be in front and visible`);
  const timeoutMs = cfg.readyTimeoutMs ?? 20_000;
  const visible = await waitUntil(
    async () =>
      document.visibilityState === "visible" && (await invoke<boolean>("input_window_ready")),
    timeoutMs,
    100,
  );
  if (!visible) {
    hooks.status(`${label}: the window was not visible; the benchmark stops without a report.`);
    await invoke("input_bench_abort", {
      reason: `transport ${transport}: the window and page were not visible within ${timeoutMs / 1000} s (bring the Atlas window to the front)`,
    });
    return;
  }
  // The measurement starts here: the shell drops what it logged during the
  // wait (passes, events, handler times) and the page starts counting.
  await invoke("input_bench_begin");
  fwd.stats = stats;
  await clockBurst(clock);
  // Time the page spends hidden (#50): a hidden page's timers are throttled.
  let hiddenMs = 0;
  let hiddenSince = document.visibilityState === "hidden" ? performance.now() : NaN;
  const onVisibility = () => {
    if (document.visibilityState === "hidden") {
      hiddenSince = performance.now();
    } else if (!Number.isNaN(hiddenSince)) {
      hiddenMs += performance.now() - hiddenSince;
      hiddenSince = NaN;
    }
  };
  document.addEventListener("visibilitychange", onVisibility);
  const pacing: Pacing = { ticks: [], dropped: 0 };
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
    for (let s = cfg.realSecs; s > 0 && !hooks.cancelled(); s--) {
      hooks.status(
        `${label}: move the mouse, drag with each button, scroll and press keys (arrows, W A S D, + -, Q E, R F) for ${s} s more`,
      );
      await sleep(1000);
    }
    hooks.status(`${label}: synthetic burst starting, hands off`);
    await synthetic(cfg, hooks, pacing);
    const deadline = performance.now() + 10_000;
    while (fwd.pending > 0 && performance.now() < deadline) await sleep(10);
  } finally {
    clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisibility);
    if (!Number.isNaN(hiddenSince)) hiddenMs += performance.now() - hiddenSince;
  }
  if (hooks.cancelled()) return;
  while (busy) await sleep(10);
  await clockBurst(clock);
  hooks.status(`${label}: sending results`);
  const group = <T,>(m: Map<string, T>) =>
    [...m].map(([k, values]) => {
      const [kind, source] = k.split(".");
      return { kind, source, values };
    });
  const part = {
    transport,
    timerStepMs: step,
    crossOriginIsolated: self.crossOriginIsolated,
    clock,
    rtt: group(stats.rtt),
    sent: group(stats.sent),
    realSecs: cfg.realSecs,
    generator: pacing.ticks,
    droppedSlots: pacing.dropped,
    hiddenMs,
  };
  const reply = await invoke<{ done: boolean }>("input_bench_part", { part });
  if (reply.done) {
    hooks.status("Input benchmark finished; the shell writes the report and closes.");
  } else {
    location.reload();
  }
}
