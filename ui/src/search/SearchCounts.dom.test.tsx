// Search result faults (#521): one count, the kept set read out and shown in
// the docked rail, one "Nothing matches.", Enter on a text hit asks for the
// code, row names for screen readers, chips that say their state, and the
// mock shaped like the back end (not a topic, waiting line, no text index).
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useSyncExternalStore } from "react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import { applyEvent } from "../state/reduce";
import { atlasStore, createAtlasStore, setSearchOpen } from "../state/store";
import { forgetLastQuery, KeptLine, SearchBox, SearchKey } from "./SearchBox";
import { getKeptLabel, setKeptLabel } from "./kept";
import { onCodeRequest, type CodeRequest } from "./openCode";
import type { KeyValue } from "./recent";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

function memory(): KeyValue {
  const data = new Map<string, string>();
  return { getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

async function settle(ms = 20) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

async function open(scenario = "small", { docked = false } = {}) {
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
      <SearchBox storage={memory()} docked={docked} />
      {docked && <KeptLine visible />}
    </>,
  );
  await settle();
  fireEvent.focus(field());
  await settle();
  return api;
}

const field = () => screen.getByRole("combobox", { name: /search files/i });
const list = () => screen.getByRole("listbox", { name: "Search results" });
const options = () => within(list()).queryAllByRole("option");
const status = () => document.querySelector(".search-status")?.textContent ?? "";

async function type(text: string, ms = 20) {
  fireEvent.change(field(), { target: { value: text } });
  await settle(ms);
}

const key = (k: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(field(), { key: k, ...init });

beforeEach(() => {
  forgetLastQuery();
  atlasStore.setState(createAtlasStore().getState());
  setKeptLabel(null);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

test("the status line counts matches, not rows: text, names and topics (#521 item 1)", async () => {
  const api = await open("big");
  const text = vi.spyOn(api, "searchText");
  await type("text:file", 250);
  const answer = await text.mock.results[0].value;
  expect(answer.total).toBe(30);
  // Eight rows and "Show all: 22 more"; the count is the 30 matches.
  expect(options()).toHaveLength(9);
  expect(within(list()).getByText("Show all: 22 more")).toBeTruthy();
  expect(status()).toBe("30 results");
  // Show all does not change the number.
  fireEvent.click(within(list()).getByText("Show all: 22 more"));
  await settle();
  expect(options()).toHaveLength(30);
  expect(status()).toBe("30 results");

  // Names, topic matches and commands each count once per match.
  const names = vi.spyOn(api, "searchNames");
  const topic = vi.spyOn(api, "searchTopic");
  await type("file", 250);
  const n = await names.mock.results.at(-1)!.value;
  const t = await topic.mock.results.at(-1)!.value;
  expect(status()).toBe(`${n.total + t.total} results`);
});

test("a count the back end capped says there may be more", async () => {
  const api = await open("big");
  const real = api.searchText.bind(api);
  vi.spyOn(api, "searchText").mockImplementation(async (q, l) => ({ ...(await real(q, l)), total: 200, totalCapped: true }));
  await type("text:file", 250);
  expect(status()).toBe("More than 200 results");
});

test("Shift+Enter reads out the files lit, the legend's number, whatever rows were listed (#521 item 1)", async () => {
  await open("small");
  // A path query lists names only: the file lights once.
  await type("src/main", 50);
  key("Enter", { shiftKey: true });
  await settle(50);
  const lit = atlasStore.getState().mirror?.highlight?.lit;
  expect(lit).toBe(1);
  expect(screen.getByTestId("search-kept").textContent).toBe("Kept 1 file lit on the map.");
});

test("docked: the rail shows the kept set's label, files lit and Clear, and reads it out (#521 item 2)", async () => {
  await open("big", { docked: true });
  await type("file", 250);
  key("Enter", { shiftKey: true });
  await settle(50);
  const h = atlasStore.getState().mirror!.highlight!;
  const line = screen.getByRole("group", { name: "Kept search results" });
  expect(line.textContent).toContain(h.label);
  expect(line.textContent).toContain(`${h.lit} files lit`);
  expect(screen.getByTestId("search-kept").querySelector("[aria-live]")?.textContent).toBe(`Kept ${h.lit} files lit on the map.`);
  fireEvent.click(within(line).getByRole("button", { name: "Clear the kept search results" }));
  await settle(50);
  expect(atlasStore.getState().mirror?.highlight).toBeNull();
  expect(screen.queryByRole("group", { name: "Kept search results" })).toBeNull();
});

test("the kept line stays hidden for a set another tool lit", async () => {
  const api = await open("big", { docked: true });
  await act(async () => {
    await api.setHighlight("Blast radius: file1.rs, 2 levels", ["0000000000000001"], [0]);
  });
  await settle();
  expect(screen.queryByRole("group", { name: "Kept search results" })).toBeNull();
  expect(screen.getByTestId("search-kept").textContent).toBe("");
});

test("text: with no hits says Nothing matches once (#521 item 4)", async () => {
  await open("small");
  await type("text:zzzzqq", 250);
  expect(screen.getAllByText("Nothing matches.")).toHaveLength(1);
});

test("Enter on a text hit selects it and asks for the code at its first line (#521 item 5)", async () => {
  const api = await open("small");
  const asked: CodeRequest[] = [];
  const stop = onCodeRequest((r) => asked.push(r));
  const select = vi.spyOn(api, "select");
  await type("text:bump", 250);
  const first = options()[0];
  expect(first.textContent).toContain("Counter::bump");
  key("ArrowDown");
  key("Enter");
  await settle(50);
  stop();
  expect(select).toHaveBeenCalledTimes(1);
  const hitId = select.mock.calls[0][0];
  expect(asked).toHaveLength(1);
  expect(asked[0]).toMatchObject({ selection: hitId, file: "0000000000000002", name: "lib.rs", path: "src/lib.rs" });
  expect(asked[0].line).toBeGreaterThan(1);
  // A topic or name row asks for no code.
  const again: CodeRequest[] = [];
  const stop2 = onCodeRequest((r) => again.push(r));
  fireEvent.focus(field());
  await type("lib", 50);
  key("Enter");
  await settle(50);
  stop2();
  expect(again).toHaveLength(0);
});

test("rows have screen-reader names with separators, and a text hit's line (#521 item 7)", async () => {
  await open("small");
  await type("lib.rs", 50);
  expect(options()[0].getAttribute("aria-label")).toBe("lib.rs, File, src/lib.rs");
  await type("text:bump", 250);
  const label = options()[0].getAttribute("aria-label") ?? "";
  expect(label).toMatch(/^Counter::bump, Symbol, src\/lib\.rs, line \d+: /);
  key("ArrowDown");
  expect(field().getAttribute("aria-activedescendant")).toBe(options()[0].id);
});

test("each kind chip toggles, says so with aria-pressed and shows a check mark (#521 item 8)", async () => {
  await open("search");
  await type("text:config", 250);
  for (const name of ["Code", "Comments", "Strings"]) {
    const chip = screen.getByRole("button", { name });
    expect(chip.getAttribute("aria-pressed")).toBe("false");
    expect(chip.querySelector(".search-chip-check")).not.toBeNull();
    fireEvent.click(chip);
    await settle();
    expect(chip.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(chip);
    await settle();
    expect(chip.getAttribute("aria-pressed")).toBe("false");
  }
  await type("tests", 700);
  for (const name of ["Strong", "Likely", "Mentioned"]) {
    const chip = screen.getByRole("button", { name });
    expect(chip.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(chip);
    await settle();
    expect(chip.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(chip);
    await settle();
    expect(chip.getAttribute("aria-pressed")).toBe("false");
  }
  // Strong only narrows the count to the Strong matches.
  fireEvent.click(screen.getByRole("button", { name: "Strong" }));
  await settle();
  // The names' own count stopped at its cap: "More than".
  expect(status()).toMatch(/^More than [\d,]+ results$/);
});

test("the realistic mock: a slow topic shows the waiting line, a plain word is not a topic (#521 item 9)", async () => {
  await open("search");
  await type("tests", 100);
  expect(screen.getByText("Looking for related files…")).toBeTruthy();
  await settle(600);
  expect(screen.queryByText("Looking for related files…")).toBeNull();
  expect(screen.getByText("Topic: Tests")).toBeTruthy();
  expect(within(list()).getByRole("group", { name: "Strong matches" })).toBeTruthy();

  await type("walker", 700);
  expect(screen.getByText('"walker" is not a topic: files that use the word.')).toBeTruthy();
  expect(within(list()).queryByRole("group", { name: "Strong matches" })).toBeNull();
  expect(within(list()).getByRole("group", { name: "Mentioned" })).toBeTruthy();
});

test("no text index yet: text: says so, once, with the back end's note (#521 item 9)", async () => {
  await open("text-not-ready");
  await type("text:config", 250);
  expect(screen.getByText("Text search is ready when the text index is. Names and topics still work.")).toBeTruthy();
  expect(screen.getByText(/no text index/)).toBeTruthy();
  expect(screen.queryByText("Nothing matches.")).toBeNull();
  await waitFor(() => expect(status()).toBe(""));
});

test("a pressed strength chip with nothing listed says so, and the count is what is listed (#521 item 10)", async () => {
  await open("search");
  await type("tests", 700);
  fireEvent.click(screen.getByRole("button", { name: "Likely" }));
  await settle();
  expect(screen.getByTestId("search-chip-empty").textContent).toBe("No Likely matches.");
  const names = Number(/(\d[\d,]*)/.exec(status())![1].replace(/,/g, ""));
  // Names and commands only: no topic match is listed.
  expect(within(list()).queryByRole("group", { name: /matches|Mentioned/ })).toBeNull();
  expect(names).toBeGreaterThan(0);

  await type("config", 700);
  fireEvent.click(screen.getByRole("button", { name: "Likely" }));
  fireEvent.click(screen.getByRole("button", { name: "Mentioned" }));
  await settle();
  // The back end counted Mentioned matches but sent the stronger ones first.
  expect(screen.getByTestId("search-chip-empty").textContent).toMatch(/^[\d,]+ Mentioned matches are not listed/);
  expect(status()).toMatch(/^More than [\d,]+ results$/);
});

function DockedBox() {
  // As the docked rail: the box is mounted only while open.
  const isOpen = useSyncExternalStore(atlasStore.subscribe, () => atlasStore.getState().local.searchOpen);
  return isOpen ? <SearchBox docked storage={memory()} /> : <button type="button">Lenses</button>;
}

async function openDocked() {
  const api = createApi(createMockBackend("small"));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live", local: { ...atlasStore.getState().local, searchOpen: true } });
  render(<DockedBox />);
  await settle(30);
  return api;
}

test("docked: the box reopens with the last query after a row was chosen (#521 item 11)", async () => {
  await openDocked();
  await type("lib", 50);
  fireEvent.click(options()[0]);
  await settle(50);
  expect(screen.queryByRole("combobox")).toBeNull();
  act(() => setSearchOpen(true));
  await settle(50);
  expect((field() as HTMLInputElement).value).toBe("lib");
  expect(options().length).toBeGreaterThan(0);
});

test("docked: focus leaving the webview keeps the box and its results; another control closes it (#521 item 12)", async () => {
  await openDocked();
  await type("lib", 50);
  fireEvent.blur(field(), { relatedTarget: null });
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(true);
  expect(options().length).toBeGreaterThan(0);
  const other = document.createElement("button");
  document.body.append(other);
  fireEvent.blur(field(), { relatedTarget: other });
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  other.remove();
});

test("a failed keep leaves the set kept before as the search's (#521 review)", async () => {
  const api = await open("big");
  await type("src/file1", 50);
  key("Enter", { shiftKey: true });
  await settle(50);
  const before = atlasStore.getState().mirror!.highlight!.label;
  expect(getKeptLabel()).toBe(before);
  vi.spyOn(api, "setHighlight").mockRejectedValue(new Error("refused"));
  vi.spyOn(console, "error").mockImplementation(() => {});
  fireEvent.focus(field());
  await type("src/file2", 50);
  key("Enter", { shiftKey: true });
  await settle(50);
  expect(getKeptLabel()).toBe(before);
});

test("the kept read-out is said once, not again when the lit count changes", async () => {
  const api = await open("big", { docked: true });
  await type("src/file1", 50);
  key("Enter", { shiftKey: true });
  await settle(50);
  const region = () => screen.getByTestId("search-kept").querySelector("[aria-live]")!.textContent;
  const said = region();
  expect(said).toMatch(/^Kept \d+ files? lit on the map\.$/);
  // The same set again from elsewhere (a live update): no new read-out.
  const label = atlasStore.getState().mirror!.highlight!.label;
  await act(async () => {
    await api.setHighlight(label, ["0000000000000001", "0000000000000002"], [0, 0]);
  });
  await settle();
  expect(atlasStore.getState().mirror!.highlight!.lit).toBe(2);
  expect(region()).toBe(said);
});
