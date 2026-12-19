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
  stop();
  matches = true;
  query.dispatchEvent(new Event("change"));
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([true, false]);
});

test("a failed startup report retries and disposal cancels outstanding retries", async () => {
  // The shell freezes Object.prototype. Fake timers try to replace an
  // inherited method, so capture only the retry callback and its handle.
  const schedule = vi.fn((_run: () => void, _delay: number) => 42);
  const cancel = vi.fn();
  vi.stubGlobal("setTimeout", schedule);
  vi.stubGlobal("clearTimeout", cancel);
  vi.spyOn(console, "warn").mockImplementation(() => {});
  let loading = true;
  const setReducedMotion = vi.fn(async (_on: boolean) => {
    if (loading) throw new Error("backend loading");
  });
  const stop = watchMotion({ setReducedMotion });
  await Promise.resolve();
  expect(schedule).toHaveBeenCalledWith(expect.any(Function), 500);
  const retry = schedule.mock.calls[0][0];
  retry();
  await Promise.resolve();
  expect(setReducedMotion).toHaveBeenCalledTimes(2);
  expect(schedule).toHaveBeenLastCalledWith(expect.any(Function), 1000);
  loading = false;
  retry();
  await Promise.resolve();
  expect(setReducedMotion).toHaveBeenCalledTimes(3);
  expect(schedule).toHaveBeenCalledTimes(2);
  stop();
  loading = true;
  const dispose = watchMotion({ setReducedMotion });
  await Promise.resolve();
  const pending = schedule.mock.calls[2][0];
  cancel.mockClear();
  dispose();
  expect(cancel).toHaveBeenCalledWith(42);
  pending();
  expect(setReducedMotion).toHaveBeenCalledTimes(4);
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
