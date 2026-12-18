import { afterEach, expect, test, vi } from "vitest";
import { motionPreference, watchMotion } from "./motion";

afterEach(() => {
  vi.useRealTimers();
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
  stop();
  matches = true;
  query.dispatchEvent(new Event("change"));
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([true, false]);
});

test("a failed startup report retries and disposal cancels outstanding retries", async () => {
  vi.useFakeTimers();
  vi.spyOn(console, "warn").mockImplementation(() => {});
  const setReducedMotion = vi.fn(async (_on: boolean) => {});
  setReducedMotion.mockRejectedValueOnce(new Error("backend loading"));
  const stop = watchMotion({ setReducedMotion });
  await vi.advanceTimersByTimeAsync(500);
  expect(setReducedMotion).toHaveBeenCalledTimes(2);
  stop();
  setReducedMotion.mockRejectedValueOnce(new Error("busy"));
  const dispose = watchMotion({ setReducedMotion });
  await vi.advanceTimersByTimeAsync(1);
  dispose();
  await vi.advanceTimersByTimeAsync(1000);
  expect(setReducedMotion).toHaveBeenCalledTimes(3);
});

test.each([true, false])("the shell override fixes map motion at %s", async (on) => {
  vi.stubGlobal("__ATLAS_SHELL__", { motionOverride: on });
  const setReducedMotion = vi.fn(async (_on: boolean) => {});
  expect(motionPreference().matches).toBe(on);
  const stop = watchMotion({ setReducedMotion });
  await Promise.resolve();
  expect(setReducedMotion).toHaveBeenCalledWith(on);
  stop();
});
