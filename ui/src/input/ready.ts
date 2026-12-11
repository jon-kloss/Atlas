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
