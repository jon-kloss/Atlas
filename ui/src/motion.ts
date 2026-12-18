import type { Api } from "./api/client.ts";

// Read matches directly in the block renderer, including during a flight.
// A round trip through the native session would lag behind a system change.
export function motionPreference(): MediaQueryList | { matches: boolean } {
  const override = (globalThis as { __ATLAS_SHELL__?: { motionOverride?: unknown } })
    .__ATLAS_SHELL__?.motionOverride;
  if (typeof override === "boolean") return { matches: override };
  if (typeof window.matchMedia !== "function") return { matches: false };
  return window.matchMedia("(prefers-reduced-motion: reduce)");
}

export function watchMotion(api: Pick<Api, "setReducedMotion">) {
  const motion = motionPreference();
  // Serialize reports so a late startup command cannot undo a newer change.
  let pending = Promise.resolve();
  const report = () => {
    pending = pending
      .then(() => api.setReducedMotion(motion.matches))
      .catch((e: unknown) => console.warn("atlas: could not report motion preference", e));
  };
  report();
  if ("addEventListener" in motion) {
    motion.addEventListener("change", report);
    return () => motion.removeEventListener("change", report);
  }
}
