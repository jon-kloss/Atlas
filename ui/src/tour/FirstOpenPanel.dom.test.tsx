// First open in the inspector (#367): the first view, the briefing's short
// form and fold, and the tour from start to finish, skip and explore.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import type { FirstOpen } from "../api/bindings";
import { atlasStore, createAtlasStore } from "../state/store";
import { applyEvent } from "../state/reduce";
import { Inspector } from "../inspector/Inspector";
import { tourStore, createTourStore } from "./store";
import { noteLit } from "../state/litSet";
import { BRIEFING_LIB } from "../api/mock/briefing";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 20));
  });

async function open(scenario = "briefing") {
  const api = createApi(createMockBackend(scenario));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    // An earlier test's backend may still send: only this one's events count.
    if (held.api !== api) return;
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await settle();
  render(<Inspector />);
  await settle();
  return api;
}

const recorded = () => (globalThis as { __atlasFirstOpen?: FirstOpen }).__atlasFirstOpen;

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
  tourStore.setState(createTourStore().getState());
  delete (globalThis as { __atlasFirstOpen?: FirstOpen }).__atlasFirstOpen;
});
afterEach(cleanup);

test("the first open is recorded once and never changes a lens the user chose", async () => {
  const api = createApi(createMockBackend("briefing"));
  await api.setLens("size");
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    if (held.api !== api) return;
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await settle();
  render(<Inspector />);
  await screen.findByTestId("briefing");
  await waitFor(() => expect(recorded()?.firstViewDone).toBe(true));
  expect(atlasStore.getState().mirror?.lens).toBe("size");
  expect(atlasStore.getState().mirror?.location.level).toBe("files");
});

test("while connections are found the briefing says so, and refreshes when they are", async () => {
  const api = await open();
  await screen.findByTestId("briefing");
  expect(screen.queryByTestId("briefing-pending")).toBeNull();
  const mirror = atlasStore.getState().mirror!;
  act(() => {
    atlasStore.setState({ mirror: { ...mirror, links: { ...mirror.links, phase: "resolving" } } });
  });
  expect(await screen.findByTestId("briefing-pending")).toBeTruthy();
  let asked = 0;
  const getBriefing = api.getBriefing;
  held.api = { ...api, getBriefing: () => ((asked += 1), getBriefing()) };
  act(() => {
    const m = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, phase: "ready", generation: m.links.generation + 1 } } });
  });
  await settle();
  expect(asked).toBe(1);
  expect(screen.queryByTestId("briefing-pending")).toBeNull();
});

test("the briefing shows three lines, folds the rest, and inserts repository text as text", async () => {
  await open();
  const b = await screen.findByTestId("briefing");
  const shown = [...b.querySelectorAll(".briefing-row")].filter((r) => !r.closest("[hidden]"));
  expect(shown.map((r) => r.getAttribute("data-row"))).toEqual(["whatThisIs", "parts", "frontDoor"]);
  // The quote holds markup: it is text.
  expect(within(b).getByText(/A small <b>made-up<\/b> tool/)).toBeTruthy();
  expect(b.querySelector("blockquote b")).toBeNull();
  expect(within(b).getByText("From README.md, lines 3 to 4")).toBeTruthy();
  const fold = within(b).getByRole("button", { name: "More about this repository" });
  expect(fold.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(fold);
  expect(fold.getAttribute("aria-expanded")).toBe("true");
  expect(within(b).getByRole("region", { name: "Landmarks" })).toBeTruthy();
  expect(within(b).getByText("The command-line front end.")).toBeTruthy();
  expect(within(b).queryByText(/who to ask/i)).toBeNull();
  // A place flies there: a file arrives at Files, not at its floors.
  fireEvent.click(within(b).getByRole("button", { name: "Fly to core/src/lib.rs" }));
  await waitFor(() => expect(atlasStore.getState().mirror?.location.level).toBe("files"));
});

test("Show me around walks six stops, lights each, and finishing clears the light", async () => {
  await open();
  const start = await screen.findByRole("button", { name: "Show me around (6 stops, about 3 minutes)" });
  fireEvent.click(start);
  const card = await screen.findByTestId("tour-card");
  expect(within(card).getByText("Stop 1 of 6")).toBeTruthy();
  expect(within(card).getByRole("heading", { name: "The city" })).toBeTruthy();
  // The city stop names districts: nothing is dimmed, the whole city is framed.
  expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull();
  expect(screen.queryByTestId("briefing")).toBeNull();
  // Stop 2: the front door, with its code hand-off.
  fireEvent.click(within(card).getByRole("button", { name: "Next" }));
  await waitFor(() => expect(within(screen.getByTestId("tour-card")).getByText("Stop 2 of 6")).toBeTruthy());
  await settle();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Tour: The front door"));
  expect(within(screen.getByTestId("tour-card")).getByRole("button", { name: "Show this file" })).toBeTruthy();
  fireEvent.click(within(screen.getByTestId("tour-card")).getByRole("button", { name: "Back" }));
  await waitFor(() => expect(within(screen.getByTestId("tour-card")).getByText("Stop 1 of 6")).toBeTruthy());
  for (let i = 0; i < 5; i++) fireEvent.click(screen.getByTestId("tour-next"));
  const last = screen.getByTestId("tour-card");
  expect(within(last).getByText("Stop 6 of 6")).toBeTruthy();
  expect(within(last).getByRole("button", { name: "Find something" })).toBeTruthy();
  expect(within(last).queryByRole("button", { name: "Turn on learning mode" })).toBeNull();
  fireEvent.click(within(last).getByRole("button", { name: "Finish" }));
  await settle();
  expect(screen.queryByTestId("tour-card")).toBeNull();
  expect(atlasStore.getState().mirror?.highlight).toBeNull();
  expect(recorded()?.tour).toBe("done");
  expect(screen.getByRole("button", { name: "Show me around again" })).toBeTruthy();
});

test("Skip records the tour as skipped and leaves a quiet way back", async () => {
  await open();
  const offer = await screen.findByTestId("tour-offer");
  fireEvent.click(within(offer).getByRole("button", { name: "Skip" }));
  await settle();
  expect(recorded()?.tour).toBe("skipped");
  expect(screen.getByRole("button", { name: "Show me around again" })).toBeTruthy();
});

test("Explore from here pauses, and the briefing offers to return to the same stop", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  await screen.findByTestId("tour-card");
  fireEvent.click(screen.getByTestId("tour-next"));
  fireEvent.click(screen.getByTestId("tour-next"));
  fireEvent.click(within(screen.getByTestId("tour-card")).getByRole("button", { name: "Explore from here" }));
  await settle();
  expect(recorded()).toMatchObject({ tour: "paused", stop: 2 });
  const back = await screen.findByRole("button", { name: "Return to the tour (stop 3 of 6)" });
  fireEvent.click(back);
  expect(within(await screen.findByTestId("tour-card")).getByText("Stop 3 of 6")).toBeTruthy();
  // Escape closes it.
  fireEvent.keyDown(screen.getByTestId("tour-card"), { key: "Escape" });
  await settle();
  expect(screen.queryByTestId("tour-card")).toBeNull();
});

test("a repository whose first open was seen gets no first view and no offer to start", async () => {
  await open("small");
  await screen.findByTestId("repo-overview");
  expect(screen.queryByTestId("briefing")).toBeNull();
  expect(screen.queryByTestId("tour-offer")).toBeNull();
  expect(recorded()).toBeUndefined();
});

test("a failed refresh mid-tour keeps the tour and its card", async () => {
  const api = await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  fireEvent.click(screen.getByTestId("tour-next"));
  await settle();
  held.api = { ...api, getBriefing: () => Promise.reject(new Error("busy")) };
  const errors = vi.spyOn(console, "error").mockImplementation(() => {});
  act(() => {
    const m = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, generation: m.links.generation + 1 } } });
  });
  await settle();
  errors.mockRestore();
  expect(within(screen.getByTestId("tour-card")).getByText("Stop 2 of 6")).toBeTruthy();
});

test("leaving the tour never clears a set the user lit since", async () => {
  const api = await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  fireEvent.click(screen.getByTestId("tour-next"));
  fireEvent.click(within(screen.getByTestId("tour-card")).getByRole("button", { name: "Explore from here" }));
  await settle();
  noteLit("Search: store");
  await act(async () => {
    await api.setHighlight("Search: store", ["0000000000000084"]);
  });
  await settle();
  fireEvent.click(within(await screen.findByTestId("tour-offer")).getByRole("button", { name: "Skip" }));
  await settle();
  expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: store");
});

test("a second folder with the same name starts its own first open", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  fireEvent.click(within(await screen.findByTestId("tour-card")).getByRole("button", { name: "Explore from here" }));
  await settle();
  expect(screen.getByRole("button", { name: /Return to the tour/ })).toBeTruthy();
  act(() => {
    const m = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...m, repo: { ...m.repo!, rootLabel: "~/other/notes" } } });
  });
  await settle();
  // Its own state: the paused tour of the first folder is not carried over.
  expect(tourStore.getState().repo).toBe("~/other/notes");
  expect(tourStore.getState().tour.status).toBe("off");
});

test("the heart hands off to Blast radius: the file is selected and the Tools panel opens", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  for (let i = 0; i < 3; i++) fireEvent.click(screen.getByTestId("tour-next"));
  const card = screen.getByTestId("tour-card");
  expect(within(card).getByText("Stop 4 of 6")).toBeTruthy();
  fireEvent.click(within(card).getByRole("button", { name: "What depends on this" }));
  await settle();
  expect(atlasStore.getState().local.openTool).toBe("tools");
  expect(atlasStore.getState().mirror?.selection?.id).toBe("0000000000000083");
  expect(tourStore.getState().tour).toEqual({ status: "paused", stop: 3 });
});

test("a stop hands off to the search box: the box opens and the tour pauses", async () => {
  await open();
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  for (let i = 0; i < 4; i++) fireEvent.click(screen.getByTestId("tour-next"));
  const card = screen.getByTestId("tour-card");
  expect(within(card).getByText("Stop 5 of 6")).toBeTruthy();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  fireEvent.click(within(card).getByRole("button", { name: "Find something" }));
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(true);
  expect(tourStore.getState().tour).toEqual({ status: "paused", stop: 4 });
});

// Bug #578: focus, the way back, stop 6 and the empty states.
const start = async () => {
  fireEvent.click(await screen.findByRole("button", { name: /Show me around/ }));
  await settle();
};

test("closing the tour by Escape, Close, Finish or Skip puts the focus on a button, not the page body (#578)", async () => {
  await open();
  await start();
  fireEvent.keyDown(screen.getByTestId("tour-card"), { key: "Escape" });
  await settle();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /Return to the tour \(stop 1 of 6\)/ }));
  fireEvent.click(screen.getByRole("button", { name: /Return to the tour/ }));
  await settle();
  fireEvent.click(within(screen.getByTestId("tour-card")).getByRole("button", { name: "Close tour" }));
  await settle();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /Return to the tour/ }));
  // Finish.
  fireEvent.click(screen.getByRole("button", { name: /Return to the tour/ }));
  await settle();
  for (let i = 0; i < 6; i++) {
    fireEvent.click(within(screen.getByTestId("tour-card")).getByTestId("tour-next"));
    await settle();
  }
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Show me around again" }));
});

test("Skip puts the focus on the quiet 'again' button (#578)", async () => {
  await open();
  fireEvent.click(within(await screen.findByTestId("tour-offer")).getByRole("button", { name: "Skip" }));
  await settle();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Show me around again" }));
});

test("after 'What depends on this' the way back stays on screen over the selection (#578)", async () => {
  const api = await open();
  await start();
  for (let i = 0; i < 3; i++) {
    fireEvent.click(screen.getByTestId("tour-next"));
    await settle();
  }
  expect(screen.getByTestId("tour-card").textContent).toContain("Stop 4 of 6");
  fireEvent.click(screen.getByRole("button", { name: "What depends on this" }));
  await settle();
  expect(screen.queryByTestId("briefing")).toBeNull();
  const back = screen.getByRole("button", { name: "Return to the tour (stop 4 of 6)" });
  expect(document.activeElement).toBe(back);
  fireEvent.click(back);
  await settle();
  expect((await api.getSnapshot()).selection).toBeNull();
  expect(screen.getByTestId("tour-card").textContent).toContain("Stop 4 of 6");
  expect(screen.queryByTestId("tour-return")).toBeNull();
});

test("stop 6 does not repeat its title in its body (#578)", async () => {
  await open();
  await start();
  for (let i = 0; i < 5; i++) {
    fireEvent.click(screen.getByTestId("tour-next"));
    await settle();
  }
  const card = screen.getByTestId("tour-card");
  expect(card.textContent).toContain("Stop 6 of 6");
  expect(card.textContent?.match(/Where to next/g)).toHaveLength(1);
});

test("a repository with no files and no stops offers no tour (#578)", async () => {
  await open("briefing-empty");
  expect(await screen.findByTestId("briefing")).toBeTruthy();
  expect(screen.queryByTestId("tour-offer")).toBeNull();
  expect(screen.queryByRole("button", { name: /Show me around/ })).toBeNull();
});

test("without connections the rows say so and the tour has fewer stops (#578)", async () => {
  await open("briefing-nolinks");
  expect(await screen.findByRole("button", { name: /Show me around \(4 stops/ })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "More about this repository" }));
  expect(screen.getByRole("region", { name: "Landmarks" }).textContent).toContain("not found yet");
});

test("a set another writer lit since survives the tour closing (#578)", async () => {
  const api = await open();
  await start();
  fireEvent.click(screen.getByTestId("tour-next"));
  await settle();
  expect((await api.getSnapshot()).highlight?.label).toBe("Tour: The front door");
  noteLit("Search: other");
  await api.setHighlight("Search: other", [BRIEFING_LIB.id]);
  fireEvent.keyDown(screen.getByTestId("tour-card"), { key: "Escape" });
  await settle();
  expect((await api.getSnapshot()).highlight?.label).toBe("Search: other");
});
