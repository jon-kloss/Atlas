// Text and topic results, kept on the map (#485): `text:` lists lines, a plain
// word lists Strong, Likely and Mentioned with reasons, Shift+Enter lights the
// set, Esc puts it out, and a blast radius lit since is never put out by it.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { ApiFailure } from "../api/backend";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import { applyEvent } from "../state/reduce";
import { atlasStore, createAtlasStore } from "../state/store";
import { forgetLastQuery, SearchBox, SearchKey } from "./SearchBox";
import { getKeptLabel, setKeptLabel } from "./kept";
import type { KeyValue } from "./recent";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const id = (n: number) => n.toString(16).padStart(16, "0");

function memory(): KeyValue & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

async function settle(ms = 20) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

async function open(scenario = "small", storage = memory()) {
  const api = createApi(createMockBackend(scenario));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await settle(30);
  render(
    <>
      <SearchKey />
      <SearchBox storage={storage} />
    </>,
  );
  await settle();
  return { api, storage };
}

const field = () => screen.getByRole("combobox", { name: /search files/i });
const list = () => screen.getByRole("listbox", { name: "Search results" });
const options = () => within(list()).queryAllByRole("option");
const groupNames = () => within(list()).queryAllByRole("group").map((g) => g.getAttribute("aria-labelledby") && document.getElementById(g.getAttribute("aria-labelledby")!)?.textContent);

async function type(text: string) {
  fireEvent.change(field(), { target: { value: text } });
  await settle();
}

function key(k: string, init: KeyboardEventInit = {}) {
  fireEvent.keyDown(field(), { key: k, ...init });
}

const highlight = () => atlasStore.getState().mirror?.highlight ?? null;

beforeEach(() => {
  forgetLastQuery();
  atlasStore.setState(createAtlasStore().getState());
  (globalThis as { __atlasPreviewCalls?: unknown[] }).__atlasPreviewCalls = [];
  setKeptLabel(null);
});
afterEach(() => {
  vi.restoreAllMocks();
});

async function openBox(scenario = "small") {
  const r = await open(scenario);
  fireEvent.focus(field());
  await settle();
  return r;
}

test("name export includes repository matches and drops a cancelled query's stale hits", async () => {
  const { api } = await openBox();
  const save = vi.spyOn(api, "exportList");
  await type("src/main");
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export CSV" })); });
  expect(save.mock.calls[0][0]).toEqual({
    name: "search-names", columns: ["kind", "match", "field", "path"],
    rows: [["file", "src/main.rs", "path", "src/main.rs"]],
  });
  const answer = await api.searchNames("ma", 10);
  vi.spyOn(api, "searchNames").mockResolvedValue({ ...answer, cancelled: true });
  await type("li");
  expect(screen.queryByRole("button", { name: "Export CSV" })).toBeNull();
});

test("text export uses the chips and lists line numbers without source excerpts", async () => {
  const { api } = await openBox();
  const save = vi.spyOn(api, "exportList");
  await type("text:main");
  const button = await screen.findByRole("button", { name: "Export JSON" });
  await act(async () => { fireEvent.click(button); });
  fireEvent.click(screen.getByRole("button", { name: "Strings" }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export JSON" })); });
  const [table] = save.mock.calls[1];
  expect(table.name).toBe("search-text");
  expect(table.rows.length).toBeGreaterThan(0);
  expect(table.rows.length).toBeLessThan(save.mock.calls[0][0].rows.length);
  for (const row of table.rows) {
    expect(row[3]).toContain("string");
    expect(row[4]).toMatch(/^\d+(, \d+)*$/);
  }
});

test("topic export separates topic evidence from names and includes folded matches", async () => {
  const { api } = await openBox("search");
  const save = vi.spyOn(api, "exportList");
  await type("tests");
  await screen.findByRole("group", { name: "Strong matches" }, { timeout: 3000 });
  fireEvent.change(screen.getByRole("combobox", { name: "List to export" }), { target: { value: "topic" } });
  fireEvent.click(screen.getByRole("button", { name: "Strong", exact: true }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export CSV" })); });
  const [table] = save.mock.calls[0];
  expect(table.name).toBe("search-topic");
  expect(table.rows.length).toBeGreaterThan(8);
  expect(table.rows.every((r) => r[0] === "strong" && r[1] && r[2])).toBe(true);
});

test("text: lists hits with their lines under a Text group, and chips narrow them", async () => {
  await openBox();
  await type("text:main");
  await settle(200);
  expect(groupNames()).toEqual(["Text"]);
  const rows = options();
  expect(rows.length).toBeGreaterThan(0);
  expect(rows[0].textContent).toMatch(/line \d+/);
  // Chips: Strings only leaves the hits with a string, fewer than all.
  fireEvent.click(screen.getByRole("button", { name: "Strings" }));
  await settle();
  expect(options().length).toBeGreaterThan(0);
  expect(options().length).toBeLessThan(rows.length);
  // No chip pressed lists them all again.
  fireEvent.click(screen.getByRole("button", { name: "Strings" }));
  await settle();
  expect(options().length).toBe(rows.length);
});

test("text: rows say how many more lines match only when there are more than are shown", async () => {
  // The search mock: a symbol has four lines with "config", a file one.
  await openBox("search");
  await type("text:config");
  await settle(250);
  expect(options().some((r) => /1 more line$/.test(r.textContent ?? ""))).toBe(true);
  // One line more is said in the singular (#562).
  expect(options().some((r) => /1 more lines/.test(r.textContent ?? ""))).toBe(false);
  // "reads" is on one line of each file: no row says more.
  await type("text:reads");
  await settle(250);
  expect(options().length).toBeGreaterThan(0);
  expect(options().every((r) => !/more line/.test(r.textContent ?? ""))).toBe(true);
});

test("text: with no words says what to type, and a text index that is not ready is said plainly", async () => {
  const { api } = await openBox();
  await type("text:");
  expect(screen.getByText(/Type words after text:/)).toBeTruthy();
  vi.spyOn(api, "searchText").mockRejectedValue(new ApiFailure({ code: "notFound", message: "no text index" }));
  await type("text:main");
  expect(screen.getByText(/Text search is ready when the text index is/)).toBeTruthy();
});

test("a topic lists matches grouped Strong, Likely, Mentioned, each with why", async () => {
  await openBox("search");
  await type("tests");
  await settle(700);
  const names = groupNames();
  expect(names).toContain("Strong matches");
  const strong = within(list()).getByRole("group", { name: "Strong matches" });
  expect(strong.textContent).toMatch(/test file/);
  expect(strong.textContent).toMatch(/folder tests\//);
  expect(strong.textContent).toMatch(/\d+ more reasons?/);

  expect(screen.getByText("Topic: Tests")).toBeTruthy();
  // Level 3 note once, under the first topic group.
  expect(screen.getAllByText(/say how sure each match is/)).toHaveLength(1);
  // Strong comes before Likely and Mentioned.
  const order = names.filter((n) => /matches|Mentioned/.test(n ?? ""));
  expect(order[0]).toBe("Strong matches");
  // Fewer Strong matches than the cap: Likely ones follow, their reasons with lines.
  await type("config");
  await settle(700);
  const likely = within(list()).getByRole("group", { name: "Likely matches" });
  expect(likely.textContent).toMatch(/line \d+/);
  // Short words and paths are names only.
  await type("ma");
  expect(groupNames()).not.toContain("Strong matches");
  await type("src/main");
  expect(groupNames()).not.toContain("Strong matches");
});

test("Shift+Enter keeps the topic set lit with a tier per strength, and closes the box", async () => {
  const { api } = await openBox("search");
  const set = vi.spyOn(api, "setHighlight");
  await type("tests");
  await settle(700);
  key("Enter", { shiftKey: true });
  await settle(50);
  expect(set).toHaveBeenCalledTimes(1);
  const [label, nodes, tiers] = set.mock.calls[0];
  expect(label).toBe("tests (topic)");
  expect(nodes.length).toBeGreaterThan(0);
  expect(tiers).toHaveLength(nodes.length);
  expect(tiers![0]).toBe(0);
  expect(highlight()?.label).toBe("tests (topic)");
  expect(getKeptLabel()).toBe("tests (topic)");
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  // The pill shows the query while its results are lit (#492)...
  expect((field() as HTMLInputElement).value).toBe("tests");
  // ...and the placeholder once they are put out.
  await api.clearHighlight();
  await settle(50);
  expect((field() as HTMLInputElement).value).toBe("");
});

test("Esc and Enter on a result leave the placeholder, not the old query (#492)", async () => {
  await openBox();
  await type("ma");
  await settle(100);
  key("Escape");
  await settle(50);
  expect((field() as HTMLInputElement).value).toBe("");
  await type("ma");
  await settle(100);
  key("ArrowDown");
  key("Enter");
  await settle(50);
  expect((field() as HTMLInputElement).value).toBe("");
});

test("Shift+Enter on text: keeps the files of the hits at one tier", async () => {
  const { api } = await openBox();
  const set = vi.spyOn(api, "setHighlight");
  await type("text:main");
  await settle(200);
  key("Enter", { shiftKey: true });
  await settle(50);
  const [label, nodes, tiers] = set.mock.calls[0];
  expect(label).toBe("main (text)");
  expect(new Set(nodes).size).toBe(nodes.length);
  expect(tiers!.every((t) => t === 0)).toBe(true);
});

test("Shift+Enter with no results keeps nothing and says so", async () => {
  const { api } = await openBox();
  const set = vi.spyOn(api, "setHighlight");
  await type("text:zzzzqq");
  await settle(200);
  key("Enter", { shiftKey: true });
  await settle();
  expect(set).not.toHaveBeenCalled();
  expect(screen.getByText("Nothing to keep: no results.")).toBeTruthy();
});

test("Esc with the box closed puts the kept results out; a blast radius lit since stays", async () => {
  const { api } = await openBox();
  await type("main");
  await settle(250);
  key("Enter", { shiftKey: true });
  await settle(50);
  expect(highlight()).not.toBeNull();
  // Esc in the closed box's page.
  fireEvent.keyDown(window, { key: "Escape" });
  await settle(50);
  expect(highlight()).toBeNull();

  // Keep again, then the Blast radius tool lights over it: Esc leaves that set alone.
  atlasStore.setState({ local: { ...atlasStore.getState().local, searchOpen: true } });
  await type("main");
  await settle(250);
  key("Enter", { shiftKey: true });
  await settle(50);
  await api.setHighlight("Blast radius: main, 2 levels", [id(1)], [0]);
  await settle(50);
  fireEvent.keyDown(window, { key: "Escape" });
  await settle(50);
  expect(highlight()?.label).toBe("Blast radius: main, 2 levels");
});

test("the query's HTML stays text in the kept label and the rows", async () => {
  const { api } = await openBox();
  const set = vi.spyOn(api, "setHighlight");
  await type("text:<b>x</b>");
  await settle(200);
  expect(document.querySelector(".search-list b")).toBeNull();
  // The mock finds no hit for it: nothing is kept, and nothing lit carries markup.
  key("Enter", { shiftKey: true });
  await settle();
  expect(set).not.toHaveBeenCalled();
});

test("an older topic answer never replaces a newer one", async () => {
  const { api } = await openBox("search");
  const real = api.searchTopic.bind(api);
  vi.spyOn(api, "searchTopic").mockImplementation(async (q, l) => {
    if (q !== "config") return real(q, l);
    // The older answer comes back after the newer one, as if it were slow.
    await new Promise((r) => setTimeout(r, 1500));
    return { ...(await real("config", l)), cancelled: false };
  });
  await type("config");
  await type("tests");
  await settle(1800);
  const strong = within(list()).getByRole("group", { name: "Strong matches" });
  expect(strong.textContent).toMatch(/test file/);
  expect(strong.textContent).not.toMatch(/configuration file/);
});

test("Esc that closes the box does not also clear a kept set", async () => {
  await openBox();
  await type("main");
  await settle(250);
  key("Enter", { shiftKey: true });
  await settle(50);
  fireEvent.keyDown(document.body, { key: "k", ctrlKey: true });
  atlasStore.setState({ local: { ...atlasStore.getState().local, searchOpen: true } });
  await settle();
  key("Escape");
  await settle(50);
  expect(highlight()?.label).toBe("main (topic)");
});

test("Shift+Enter before the answer to the edited query arrives keeps nothing stale", async () => {
  const { api } = await openBox();
  const set = vi.spyOn(api, "setHighlight");
  await type("text:main");
  await settle(200);
  fireEvent.change(field(), { target: { value: "text:mainx" } });
  key("Enter", { shiftKey: true });
  await settle(20);
  expect(set).not.toHaveBeenCalled();
});

test("Enter and a click on a text hit ask for its code at the first matching line (#528)", async () => {
  const { api } = await openBox();
  const show = vi.spyOn(api, "showCode");
  await type("text:main");
  await settle(200);
  const first = options()[0];
  // The search mock's first hit is main's symbol: its first matching line is 10 (#521).
  expect(first.textContent).toMatch(/line 10/);
  key("Enter");
  await settle(50);
  expect(show).toHaveBeenCalledTimes(1);
  expect(show.mock.calls[0][1]).toBe(10);
  const asked = atlasStore.getState().mirror?.codeRequest;
  expect(asked?.line).toBe(10);
  expect(asked?.seq).toBe(1);
  // The same hit again: a new seq, so the code opens again.
  fireEvent.focus(field());
  await settle();
  await type("text:main");
  await settle(200);
  fireEvent.click(options()[0]);
  await settle(50);
  expect(show).toHaveBeenCalledTimes(2);
  expect(atlasStore.getState().mirror?.codeRequest?.seq).toBe(2);
});

test("a line the file no longer has leaves the selection and the flight alone (#528)", async () => {
  const { api } = await openBox();
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(api, "showCode").mockRejectedValue(new ApiFailure({ code: "notFound", message: "past the end" }));
  const fly = vi.spyOn(api, "flyTo");
  await type("text:main");
  await settle(200);
  key("Enter");
  await settle(50);
  expect(atlasStore.getState().mirror?.selection).not.toBeNull();
  expect(fly).toHaveBeenCalledTimes(1);
});
