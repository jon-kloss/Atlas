import { afterEach, expect, test, vi } from "vitest";
import { motionPreference, watchMotion } from "./motion";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("reports the initial match, follows changes in order and releases the listener", async () => {
  const query = window.matchMedia("(prefers-reduced-motion: reduce)");
  let matches = true;
  Object.defineProperty(query, "matches", { get: () => matches });
  const media = vi.spyOn(window, "matchMedia").mockReturnValue(query);
  const calls: boolean[] = [];
  let release!: () => void;
  const first = new Promise<void>((resolve) => { release = resolve; });
  const stop = watchMotion({
    async setReducedMotion(on) {
      calls.push(on);
      if (calls.length === 1) await first;
    },
  });
  expect(media).toHaveBeenCalledWith("(prefers-reduced-motion: reduce)");
  await Promise.resolve();
  matches = false;
  query.dispatchEvent(new Event("change"));
  await Promise.resolve();
  expect(calls).toEqual([true]);
  release();
  await vi.waitFor(() => expect(calls).toEqual([true, false]));
  stop?.();
  matches = true;
  query.dispatchEvent(new Event("change"));
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([true, false]);
});

test.each([true, false])("the shell override fixes map motion at %s", async (on) => {
  vi.stubGlobal("__ATLAS_SHELL__", { motionOverride: on });
  const setReducedMotion = vi.fn(async (_on: boolean) => {});
  expect(motionPreference().matches).toBe(on);
  expect(watchMotion({ setReducedMotion })).toBeUndefined();
  await Promise.resolve();
  expect(setReducedMotion).toHaveBeenCalledWith(on);
});
