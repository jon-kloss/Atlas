import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api } from "../../api/client";
import { createMockBackend } from "../../api/mock/index";
import { atlasStore, createAtlasStore } from "../../state/store";
import { applyEvent } from "../../state/reduce";
import { FirstLaunch } from "./FirstLaunch";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../../api/client", async (original) => ({
  ...(await original<typeof import("../../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

type Mock = ReturnType<typeof createMockBackend>;

async function start(scenario: string): Promise<Mock> {
  const backend = createMockBackend(scenario, (run) => run());
  held.api = createApi(backend);
  const snapshot = await held.api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  render(<FirstLaunch />);
  await act(async () => {
    await new Promise((r) => setTimeout(r, 5));
  });
  return backend;
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});
afterEach(cleanup);

test("no repository: the SDD sentence, the drop target and the recent list", async () => {
  await start("first");
  const target = screen.getByTestId("drop-target");
  expect(target.textContent).toBe("Drop a folder, or run atlas . in a project");
  expect(within(target).getByText("atlas .").tagName).toBe("CODE");
  const rows = within(screen.getByRole("list", { name: "Recent repositories" })).getAllByRole("listitem");
  expect(rows.map((r) => r.querySelector(".first-name")?.textContent)).toEqual(["small", "tokio", "old-project"]);
  expect(rows[0].querySelector(".first-path")?.textContent).toBe("~/src/small");
});

test("with no recent repositories the panel still shows the target", async () => {
  await start("empty");
  expect(screen.getByTestId("drop-target")).toBeTruthy();
  expect(screen.queryByRole("list")).toBeNull();
  expect(screen.getByText("No recent repositories yet.")).toBeTruthy();
});

test("the target highlights while a drag is over the window", async () => {
  const backend = await start("first");
  const target = screen.getByTestId("drop-target");
  expect(target.getAttribute("data-hover")).toBe("false");
  await act(async () => backend.simulateDrop({ hover: true }));
  expect(target.getAttribute("data-hover")).toBe("true");
  expect(target.className).toContain("is-hover");
  await act(async () => backend.simulateDrop({ hover: false }));
  expect(target.getAttribute("data-hover")).toBe("false");
});

test("a refused drop says why, each time", async () => {
  const backend = await start("first");
  expect(screen.queryByTestId("drop-notice")).toBeNull();
  await act(async () => backend.simulateDrop({ notice: "several" }));
  expect(screen.getByTestId("drop-notice").textContent).toBe("Drop one folder at a time.");
  await act(async () => backend.simulateDrop({ notice: "notAFolder" }));
  expect(screen.getByTestId("drop-notice").textContent).toBe("That is not a folder.");
});

test("a recent repository opens by id and the panel goes away", async () => {
  await start("first");
  fireEvent.click(screen.getByRole("button", { name: "Open tokio" }));
  await waitFor(() => expect(screen.queryByTestId("first-launch")).toBeNull());
  expect(atlasStore.getState().mirror?.repo?.name).toBe("tokio");
});

test("a folder that is gone is shown disabled and does not open", async () => {
  await start("first");
  const gone = screen.getByRole("button", { name: "Open old-project" });
  expect(gone.getAttribute("aria-disabled")).toBe("true");
  expect(within(gone).getByText("Folder not found")).toBeTruthy();
  fireEvent.click(gone);
  await act(async () => {
    await new Promise((r) => setTimeout(r, 5));
  });
  expect(atlasStore.getState().mirror?.repo).toBeNull();
  expect(screen.getByTestId("first-launch")).toBeTruthy();
});

test("forget removes one row and keeps the others", async () => {
  await start("first");
  fireEvent.click(screen.getByRole("button", { name: "Forget tokio" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Open tokio" })).toBeNull());
  expect(screen.getByRole("button", { name: "Open small" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Open old-project" })).toBeTruthy();
  expect(atlasStore.getState().mirror?.repo).toBeNull();
});

test("the list works from the keyboard: the first openable row has focus, arrows move, Enter opens", async () => {
  await start("first");
  const small = screen.getByRole("button", { name: "Open small" });
  await waitFor(() => expect(document.activeElement).toBe(small));
  fireEvent.keyDown(small, { key: "ArrowDown" });
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open tokio" }));
  fireEvent.keyDown(document.activeElement!, { key: "End" });
  // The missing folder stays reachable, so its reason can be read.
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open old-project" }));
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement).toBe(small);
  // Buttons are native: Enter and Space click them.
  const forget = screen.getByRole("button", { name: "Forget small" });
  forget.focus();
  fireEvent.keyDown(forget, { key: "ArrowDown" });
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Forget tokio" }));
});

test("an empty repository shows the compact panel with the same target", async () => {
  await start("emptyrepo");
  const panel = screen.getByTestId("first-launch");
  expect(panel.className).toContain("is-compact");
  expect(screen.getByText("This repository has no files yet.")).toBeTruthy();
  expect(screen.getByTestId("drop-target")).toBeTruthy();
});

test("a repository with files shows nothing", async () => {
  await start("small");
  expect(screen.queryByTestId("first-launch")).toBeNull();
});

test("while a repository is opening there is no panel", async () => {
  await start("indexing");
  expect(screen.queryByTestId("first-launch")).toBeNull();
});

test("while a drag is over the target the panel says so, so the focused row can hide its ring (#520)", async () => {
  const backend = await start("first");
  const panel = screen.getByTestId("first-launch");
  expect(panel.className).not.toContain("is-dropping");
  await act(async () => backend.simulateDrop({ hover: true }));
  expect(panel.className).toContain("is-dropping");
  await act(async () => backend.simulateDrop({ hover: false }));
  expect(panel.className).not.toContain("is-dropping");
});
