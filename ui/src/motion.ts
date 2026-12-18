import type { Api } from "./api/client.ts";
import { parseShellConfig } from "./shell.ts";

// Read matches directly in the block renderer, including during a flight.
// A round trip through the native session would lag behind a system change.
export function motionPreference(): MediaQueryList | { matches: boolean } {
  const { motionOverride } = parseShellConfig((window as { __ATLAS_SHELL__?: unknown }).__ATLAS_SHELL__);
  if (motionOverride !== null) return { matches: motionOverride };
  if (typeof window.matchMedia !== "function") return { matches: false };
  return window.matchMedia("(prefers-reduced-motion: reduce)");
}

export function watchMotion(api: Pick<Api, "setReducedMotion">) {
  const motion = motionPreference();
  // Serialize reports so a late startup command cannot undo a newer change.
  let sending = false;
  let stopped = false;
  let retry: number | undefined;
  let delay = 500;
  async function report() {
    if (sending || stopped) return;
    window.clearTimeout(retry);
    const on = motion.matches;
    sending = true;
    try {
      await api.setReducedMotion(on);
      delay = 500;
    } catch (error) {
      // The backend may still be loading. Retry the current match, even
      // when the system doesn't issue another change event.
      if (!stopped) {
        console.warn("atlas: retrying motion preference", error);
        retry = window.setTimeout(report, delay);
        delay = Math.min(delay * 2, 8000);
      }
    } finally {
      sending = false;
      if (motion.matches !== on) void report();
    }
  }
  if ("addEventListener" in motion) motion.addEventListener("change", report);
  void report();
  return () => {
    stopped = true;
    window.clearTimeout(retry);
    if ("removeEventListener" in motion) motion.removeEventListener("change", report);
  };
}
