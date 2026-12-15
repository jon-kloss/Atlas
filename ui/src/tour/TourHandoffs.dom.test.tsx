// Bug #609: the Return bar resumes the tour in one click under React's
// development mode, a kept search set comes back when the tour lets go of
// the map, and the focus lands on a button after the search and map
// hand-offs, never on the page body.
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import { atlasStore, createAtlasStore, setSearchOpen } from "../state/store";
import { applyEvent } from "../state/reduce";
import { noteLit } from "../state/litSet";
import { Inspector } from "../inspector/Inspector";
import { tourStore, createTourStore } from "./store";
import { BRIEFING_LIB, BRIEFING_MAIN } from "../api/mock/briefing";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 20));
  });

async function open({ strict = false } = {}) {
  const api = createApi(createMockBackend("briefing"));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    if (held.api !== api) return;
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await settle();
  render(strict ? <StrictMode><Inspector /></StrictMode> : <Inspector />);
  await settle();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  await settle();
  return api;
}

const card = () => screen.getByTestId("tour-card");
async function next(times: number) {
  for (let i = 0; i < times; i++) {
    fireEvent.click(within(card()).getByTestId("tour-next"));
    await settle();
  }
}

/** Keeps a search set lit the way the search box does (Shift+Enter). */
async function keepSearch(api: Api) {
  const nodes = [BRIEFING_LIB.id, BRIEFING_MAIN.id];
  noteLit("store (topic)", { nodes, tiers: [0, 1] });
  await api.setHighlight("store (topic)", nodes, [0, 1]);
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
  tourStore.setState(createTourStore().getState());
  noteLit(null);
});
afterEach(cleanup);

test("under StrictMode, one click on the Return bar shows the tour card again (#609)", async () => {
  await open({ strict: true });
  await next(3);
  fireEvent.click(within(card()).getByRole("button", { name: "What depends on this" }));
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Return to the tour (stop 4 of 6)" }));
  await settle();
  expect(tourStore.getState().tour).toEqual({ status: "running", stop: 3 });
  expect(card().textContent).toContain("Stop 4 of 6");
});

for (const how of ["Close", "Escape", "Finish"] as const) {
  test(`closing the tour by ${how} after a lit stop puts the kept search set back (#609)`, async () => {
    const api = await open();
    await keepSearch(api);
    await next(1);
    expect((await api.getSnapshot()).highlight?.label).toBe("Tour: The front door");
    if (how === "Close") fireEvent.click(within(card()).getByRole("button", { name: "Close tour" }));
    else if (how === "Escape") fireEvent.keyDown(card(), { key: "Escape" });
    else await next(5);
    await settle();
    const highlight = (await api.getSnapshot()).highlight;
    expect(highlight?.label).toBe("store (topic)");
    expect(highlight?.lit).toBe(2);
  });
}

test("the legend's Clear forgets the kept set: closing the tour then leaves nothing lit (#609)", async () => {
  const api = await open();
  await keepSearch(api);
  await next(1);
  noteLit(null);
  await api.clearHighlight();
  fireEvent.click(within(card()).getByRole("button", { name: "Close tour" }));
  await settle();
  expect((await api.getSnapshot()).highlight).toBeNull();
});

test("Escape out of the search hand-off puts the focus on the way back to the tour (#609)", async () => {
  await open();
  await next(4);
  fireEvent.click(within(card()).getByRole("button", { name: "Find something" }));
  await settle();
  // The search box is not mounted here; the box was open, so nothing took the focus.
  expect(document.activeElement).toBe(document.body);
  act(() => setSearchOpen(false));
  await settle();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Return to the tour (stop 5 of 6)" }));
});

test("'Explore the map' puts the focus on the way back to the tour (#609)", async () => {
  await open();
  fireEvent.click(within(card()).getByRole("button", { name: "Explore the map" }));
  await settle();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Return to the tour (stop 1 of 6)" }));
});

test("a set kept in another repository is never put back (#609 review)", async () => {
  const api = await open();
  await keepSearch(api);
  const mirror = atlasStore.getState().mirror!;
  // Kept while another folder was open (the store is put back before React renders).
  atlasStore.setState({ mirror: { ...mirror, repo: { ...mirror.repo!, rootLabel: "~/src/other" } } });
  noteLit("store (topic)", { nodes: [BRIEFING_LIB.id], tiers: [0] });
  atlasStore.setState({ mirror });
  await next(1);
  fireEvent.click(within(card()).getByRole("button", { name: "Close tour" }));
  await settle();
  expect((await api.getSnapshot()).highlight).toBeNull();
});

test("a focus request is dropped when the focus went elsewhere, never left pending (#609 review)", async () => {
  await open();
  await next(4);
  fireEvent.click(within(card()).getByRole("button", { name: "Find something" }));
  await settle();
  const elsewhere = document.createElement("button");
  document.body.append(elsewhere);
  elsewhere.focus();
  act(() => setSearchOpen(false));
  await settle();
  expect(document.activeElement).toBe(elsewhere);
  expect(tourStore.getState().wantFocus).toBeNull();
  elsewhere.remove();
});

test("when the stop list changes, a tour closed part-way returns to the same kind of stop (#609)", async () => {
  const api = await open();
  await next(3);
  expect(card().textContent).toContain("Stop 4 of 6");
  const heart = tourStore.getState().briefing!.tour[3].kind;
  fireEvent.keyDown(card(), { key: "Escape" });
  await settle();
  // A refresh with the first two stops gone: the heart is now stop 2 of 4.
  const full = await api.getBriefing();
  held.api = { ...api, getBriefing: async () => ({ ...full, tour: full.tour.slice(2) }) };
  const m = atlasStore.getState().mirror!;
  act(() => {
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, generation: m.links.generation + 1 } } });
  });
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Return to the tour (stop 2 of 4)" }));
  await settle();
  expect(card().getAttribute("data-stop")).toBe(heart);
});

test("when the stop list changes, Explore from here returns to the same kind of stop (#609)", async () => {
  const api = await open();
  await next(3);
  const heart = tourStore.getState().briefing!.tour[3].kind;
  fireEvent.click(within(card()).getByRole("button", { name: "Explore from here" }));
  await settle();
  const full = await api.getBriefing();
  held.api = { ...api, getBriefing: async () => ({ ...full, tour: full.tour.slice(2) }) };
  const m = atlasStore.getState().mirror!;
  act(() => {
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, generation: m.links.generation + 1 } } });
  });
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Return to the tour (stop 2 of 4)" }));
  await settle();
  expect(card().getAttribute("data-stop")).toBe(heart);
});
