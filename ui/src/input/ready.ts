// Waiting for a condition with a deadline, for the input bench's start
// (#50: a transport is measured only while the window is visible). No Tauri
// import, so it is tested under Node.

/**
 * Polls `ready` every `stepMs` until it is true (resolves `true`) or
 * `timeoutMs` have passed (resolves `false`). `ready` is checked once more
 * at the deadline.
 */
export async function waitUntil(
  ready: () => boolean | Promise<boolean>,
  timeoutMs: number,
  stepMs: number,
  now: () => number = () => performance.now(),
  sleep: (ms: number) => Promise<void> = (ms) => new Promise((r) => setTimeout(r, ms)),
): Promise<boolean> {
  const deadline = now() + timeoutMs;
  for (;;) {
    if (await ready()) return true;
    if (now() >= deadline) return false;
    await sleep(stepMs);
  }
}

/** How a series of attempts ended. */
export type Attempts<T> =
  | { kind: "done"; value: T; restarts: number }
  | { kind: "exhausted"; restarts: number }
  | { kind: "not-visible"; restarts: number }
  | { kind: "cancelled"; restarts: number }
  | { kind: "stuck"; restarts: number };

/**
 * Runs `attempt(1)`, `attempt(2)`, ... until one returns a value, at most
 * `max` times. `"retry"` asks for another attempt; `"not-visible"`,
 * `"cancelled"` and `"stuck"` end the series at once. `restarts` counts the retried
 * attempts.
 */
export async function runAttempts<T>(
  max: number,
  attempt: (n: number) => Promise<T | "retry" | "not-visible" | "cancelled" | "stuck">,
): Promise<Attempts<T>> {
  let restarts = 0;
  for (let n = 1; n <= max; n++) {
    const r = await attempt(n);
    if (r === "not-visible") return { kind: "not-visible", restarts };
    if (r === "cancelled") return { kind: "cancelled", restarts };
    if (r === "stuck") return { kind: "stuck", restarts };
    if (r !== "retry") return { kind: "done", value: r as T, restarts };
    if (n < max) restarts++;
  }
  return { kind: "exhausted", restarts };
}
