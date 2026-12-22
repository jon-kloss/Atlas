import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { api } from "../../api/client";
import { atlasStore } from "../../state/store";
import { EMPTY_SNAPSHOT } from "../../state/reduce";
import { layoutCity } from "../geometry";
import * as data from "../filterFacts";
import { LensFilterPanel, useLensFilters } from "./index";
import { newRule, empty } from "./rules";
import { keyFor, readSaved } from "./saved";

const repo = { name: "Demo", rootLabel: "demo" };
const city = layoutCity([{ id: "a", path: "src/main.ts", value: 10 }]);
const input = { repo, city, total: 7, lens: "size" as const, theme: "night" as const, selectedId: "a" };
const rule = { ...empty(), rules: [newRule()] };
const column = (value: number) => new Map([["a", { value, category: null }]]);

afterEach(() => {
  localStorage.removeItem(keyFor(repo.name, repo.rootLabel));
  vi.restoreAllMocks();
});

test("show selected-file evidence and edit, recall and delete a named expression", async () => {
  vi.spyOn(api, "listLenses").mockResolvedValue([]);
  const fetch = vi.spyOn(data, "loadFilterFacts").mockResolvedValue(column(120));
  function Panel() {
    const filters = useLensFilters(input);
    return <LensFilterPanel filters={filters} />;
  }
  render(<Panel />);
  const button = (name: string) => screen.getByRole("button", { name });
  const click = (name: string) => {
    const target = button(name);
    target.focus();
    fireEvent.click(target);
  };
  click("Filters");
  click("Add rule");
  await screen.findByText("Pass · 120");
  screen.getByText(/Only 1 of 7/);
  screen.getByText(/Matches · src\/main.ts/);
  fireEvent.change(screen.getByLabelText("Filter name"), { target: { value: "Big" } });
  click("Save filter");
  expect(document.activeElement).toBe(button("Update filter"));
  fireEvent.change(screen.getByLabelText("Value"), { target: { value: "121" } });
  screen.getByText("No matching files");
  screen.getByText("Fail · 120");
  click("Update filter");
  click("Clear filter");
  expect(document.activeElement).toBe(button("Add rule"));
  fireEvent.change(screen.getByLabelText("Saved filters"), { target: { value: "Big" } });
  await screen.findByText("No matching files");
  expect(fetch).toHaveBeenCalledTimes(1);
  click("Delete saved filter");
  expect(document.activeElement).toBe(button("Cancel"));
  click("Cancel");
  expect(document.activeElement).toBe(button("Delete saved filter"));
  click("Delete saved filter");
  click("Delete");
  expect(document.activeElement).toBe(screen.getByLabelText("Filter name"));
  expect(screen.queryByLabelText("Saved filters")).toBeNull();
  screen.getByText("No matching files");
});

test("ignore stale measurements, including late answers after repository switches", async () => {
  let finish!: (result: ReturnType<typeof column>) => void;
  vi.spyOn(data, "loadFilterFacts").mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
    .mockResolvedValue(column(12));
  const { result, rerender } = renderHook(useLensFilters, { initialProps: input });
  act(() => result.current.edit(rule));
  expect(result.current.loading).toBe(true);
  rerender({ ...input, city: { ...city } });
  await waitFor(() => expect(result.current.matched?.size).toBe(0));
  await act(async () => { finish(column(250)); });
  expect(result.current.matched?.size).toBe(0);
  rerender({ ...input, repo: { name: "Other", rootLabel: "other" } });
  expect(result.current.active).toBe(false);
  expect(result.current.matched).toBeUndefined();
});

test("an outdated connection cannot pass an exclusion, and fresh values trigger a new evaluation", async () => {
  const fetch = vi.spyOn(data, "loadFilterFacts").mockResolvedValue(column(0));
  const refresh = (measuresCurrent: boolean) => {
    const links = { ...EMPTY_SNAPSHOT.links, phase: "ready" as const, measuresCurrent };
    act(() => atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, links } }));
  };
  refresh(false);
  const { result } = renderHook(() => useLensFilters(input));
  act(() => result.current.edit({ ...empty(), rules: [{ ...newRule("dependencies"), not: true }] }));
  await waitFor(() => expect(result.current.unknown).toBe(1));
  expect(result.current.matched?.size).toBe(0);
  expect(fetch).not.toHaveBeenCalled();
  refresh(true);
  await waitFor(() => expect(result.current.matched?.has("a")).toBe(true));
});

test("merge independent saves and refuse stale updates and deletes from a second window", () => {
  const first = renderHook(() => useLensFilters(input)).result;
  const second = renderHook(() => useLensFilters(input)).result;
  const path = (value: string) => ({ ...empty(), rules: [{ ...newRule("path"), value }] });
  const saved = () => readSaved(localStorage, keyFor(repo.name, repo.rootLabel));
  for (const [view, label] of [[first, "A"], [second, "B"]] as const) {
    act(() => view.current.edit(path("src")));
    act(() => view.current.rename(label));
    act(() => view.current.save());
  }
  expect(saved()?.map(item => item.name)).toEqual(["A", "B"]);
  act(() => second.current.pick("A"));
  act(() => first.current.edit(path("main.ts")));
  act(() => first.current.save());
  act(() => second.current.edit(path("other")));
  act(() => second.current.save());
  expect(second.current.message).toContain("another window");
  expect(second.current.group).toEqual(path("other"));
  expect(saved()?.[0].group).toEqual(path("main.ts"));
  act(() => second.current.pick("A"));
  act(() => first.current.edit(path("latest")));
  act(() => first.current.save());
  act(() => second.current.remove());
  expect(second.current.message).toContain("another window");
  expect(saved()).toEqual([{ name: "A", group: path("latest") }, { name: "B", group: path("src") }]);
});

test("a custom lens replacement refreshes the existing expression on the same city", async () => {
  const fetch = vi.spyOn(data, "loadFilterFacts").mockResolvedValueOnce(column(2)).mockResolvedValue(column(0));
  const { result } = renderHook(() => useLensFilters(input));
  act(() => result.current.edit({ ...empty(), rules: [newRule("custom")] }));
  await waitFor(() => expect(result.current.matched?.size).toBe(1));
  const history = { ...EMPTY_SNAPSHOT.history, generation: EMPTY_SNAPSHOT.history.generation + 1 };
  act(() => atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, history } }));
  await waitFor(() => expect(result.current.matched?.size).toBe(0));
  expect(fetch).toHaveBeenCalledTimes(2);
});
