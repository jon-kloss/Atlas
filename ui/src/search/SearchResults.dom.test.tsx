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
import { SearchBox, SearchKey } from "./SearchBox";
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
  atlasStore.setState(createAtlasStore().getState());
  (globalThis as { __atlasPreviewCalls?: unknown[] }).__atlasPreviewCalls = [];
  setKeptLabel(null);
});
afterEach(() => {
  vi.restoreAllMocks();
});

async function openBox() {
  const r = await open();
  fireEvent.focus(field());
  await settle();
  return r;
}

test("text: lists hits with their lines under a Text group, and chips narrow them", async () => {
  await openBox();
  await type("text:main");
  await settle(200);
  expect(groupNames()).toEqual(["Text"]);
  const rows = options();
  expect(rows.length).toBeGreaterThan(0);
  expect(rows[0].textContent).toMatch(/line 3/);
  // Chips: Strings only; the mock's hits are comments, so none are left.
  fireEvent.click(screen.getByRole("button", { name: "Strings" }));
  await settle();
  expect(options()).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Strings" }));
  fireEvent.click(screen.getByRole("button", { name: "Comments" }));
  await settle();
  expect(options().length).toBe(rows.length);
});

test("text: rows say how many more lines match only when there are more than are shown", async () => {
  await openBox();
  await type("text:the mock line");
  await settle(200);
  const rows = options();
  const texts = rows.map((r) => r.textContent ?? "");
  expect(texts.some((t) => /2 more lines/.test(t))).toBe(true);
  expect(texts.some((t) => /1 more line$/.test(t))).toBe(true);
  expect(texts.some((t) => /1 more lines/.test(t))).toBe(false);
  expect(texts.some((t) => !/more line/.test(t))).toBe(true);
});

test("text: with no words says what to type, and a text index that is not ready is said plainly", async () => {
  const { api } = await openBox();
  await type("text:");
  expect(screen.getByText(/Type words after text:/)).toBeTruthy();
  vi.spyOn(api, "searchText").mockRejectedValue(new ApiFailure({ code: "notFound", message: "no text index" }));
  await type("text:main");
  expect(screen.getByText(/Text search is ready when the text index is/)).toBeTruthy();
});

test("a plain word lists topic matches grouped Strong, Likely, Mentioned, each with why", async () => {
  await openBox();
  await type("main");
  await settle(250);
  const names = groupNames();
  expect(names).toContain("Strong matches");
  const strong = within(list()).getByRole("group", { name: "Strong matches" });
  expect(strong.textContent).toMatch(/imports main/);
  expect(strong.textContent).toMatch(/line 1/);
  // Level 3 note once, under the first topic group.
  expect(screen.getAllByText(/say how sure each match is/)).toHaveLength(1);
  // Strong comes before Likely and Mentioned.
  const order = names.filter((n) => /matches|Mentioned/.test(n ?? ""));
  expect(order[0]).toBe("Strong matches");
  // Short words and paths are names only.
  await type("ma");
  expect(groupNames()).not.toContain("Strong matches");
  await type("src/main");
  expect(groupNames()).not.toContain("Strong matches");
});

test("Shift+Enter keeps the topic set lit with a tier per strength, and closes the box", async () => {
  const { api } = await openBox();
  const set = vi.spyOn(api, "setHighlight");
  await type("main");
  await settle(250);
  key("Enter", { shiftKey: true });
  await settle(50);
  expect(set).toHaveBeenCalledTimes(1);
  const [label, nodes, tiers] = set.mock.calls[0];
  expect(label).toBe("main (topic)");
  expect(nodes.length).toBeGreaterThan(0);
  expect(tiers).toHaveLength(nodes.length);
  expect(tiers![0]).toBe(0);
  expect(highlight()?.label).toBe("main (topic)");
  expect(getKeptLabel()).toBe("main (topic)");
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  // The pill shows the query while its results are lit (#492)...
  expect((field() as HTMLInputElement).value).toBe("main");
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
  const { api } = await openBox();
  const real = api.searchTopic.bind(api);
  vi.spyOn(api, "searchTopic").mockImplementation(async (q, l) => {
    if (q !== "database") return real(q, l);
    await new Promise((r) => setTimeout(r, 400));
    const late = await real("main", l);
    return { ...late, query: q, hits: late.hits.map((h) => ({ ...h, reasons: h.reasons.map((r) => ({ ...r, text: "imports database" })) })) };
  });
  await type("database");
  await type("main");
  await settle(700);
  const strong = within(list()).getByRole("group", { name: "Strong matches" });
  expect(strong.textContent).toMatch(/imports main/);
  expect(strong.textContent).not.toMatch(/imports database/);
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
  expect(first.textContent).toMatch(/line 3/);
  key("Enter");
  await settle(50);
  expect(show).toHaveBeenCalledTimes(1);
  expect(show.mock.calls[0][1]).toBe(3);
  const asked = atlasStore.getState().mirror?.codeRequest;
  expect(asked?.line).toBe(3);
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
