import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api } from "../../api/client";
import { createMockBackend, scenarios } from "../../api/mock/index";
import type { Scenario } from "../../api/mock/fixture";
import { atlasStore, createAtlasStore } from "../../state/store";
import { applyEvent } from "../../state/reduce";
import { StatusRegion } from "./StatusArea";
import { ROW_HEIGHT } from "./ParseProblems";

// The components use the page's `api`; the test points it at a mock backend.
const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../../api/client", async (original) => ({
  ...(await original<typeof import("../../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

// Feeds the page's store from a mock backend. (`connect` runs once per store,
// and these components read the page's own.)
async function feed(api: Api) {
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
}

async function open(scenario: string | Scenario) {
  held.api = createApi(createMockBackend(scenario));
  await feed(held.api);
  // Let the scenario's script arrive.
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
  return render(<StatusRegion />);
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});
afterEach(cleanup);

test("indexing names a stage and a count, and ends at ready with the file count", async () => {
  await open("indexing");
  // The script ran to its end: ready, 3 files, 2 problems.
  expect(screen.getByTestId("status-text").textContent).toBe("Ready: 3 files");
  expect(screen.getByRole("button", { name: "2 parse problems" })).toBeTruthy();
  // Nothing for AI state or agents: absent, not placeholders.
  expect(document.body.textContent).not.toMatch(/\bAI\b|agent/i);
  expect(screen.queryByTestId("status-fps")).toBeNull();
});

test("the line changes as events arrive", async () => {
  held.api = createApi(createMockBackend("indexing"));
  await feed(held.api);
  render(<StatusRegion />);
  expect(screen.getByTestId("status-text").textContent).toMatch(/^Indexing/);
  await waitFor(() => expect(screen.getByTestId("status-text").textContent).toBe("Ready: 3 files"));
});

test("the updating state says so", async () => {
  await open("updating");
  expect(screen.getByTestId("status-text").textContent).toBe("Updating");
});

test("a non-git folder shows the notice once, and it can be dismissed", async () => {
  await open("nogit");
  expect(screen.getAllByText(/Not a git repository/)).toHaveLength(1);
  const dismiss = screen.getByRole("button", { name: "Dismiss" });
  dismiss.focus();
  fireEvent.click(dismiss);
  expect(screen.queryByText(/Not a git repository/)).toBeNull();
  expect(document.activeElement).toBe(screen.getByTestId("status-text").parentElement);
  expect(screen.getByTestId("status-text").textContent).toBe("Ready: 3 files");
});

test("low-power mode shows its notice", async () => {
  await open("lowpower");
  expect(screen.getByText(/Low-power mode is on/)).toBeTruthy();
});

test("an index error shows the message, the log path and a working rebuild", async () => {
  await open("error");
  const alert = screen.getByRole("alert");
  expect(within(alert).getByText(/cache folder is read-only/)).toBeTruthy();
  expect(within(alert).getByText("~/.cache/atlas/logs/index.log")).toBeTruthy();
  await within(alert).findByText("No index is available yet.");
  expect(alert.textContent).not.toMatch(/last good index/i);
  // The error cannot be dismissed away.
  expect(within(alert).queryByRole("button", { name: "Dismiss" })).toBeNull();
  fireEvent.click(within(alert).getByRole("button", { name: "Rebuild index" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByTestId("status-text").textContent).toMatch(/^Ready/);
});

test("a failed rebuild can still read the previous graph even with no progress", async () => {
  // A webview mounting after the failure never saw a Ready event.
  await open({ ...scenarios.error, firstOpenFailed: false, units: 3 });
  const alert = screen.getByRole("alert");
  await within(alert).findByText("The map shows the last good index.");
  expect(alert.textContent).not.toContain("No index is available");
});

test("the error text is inserted as text", async () => {
  await open("error");
  // Markup in an index message must not become elements.
  expect(document.querySelector("#index-error-notice b")).toBeNull();
});

test("Escape and Close both return focus to the problems button", async () => {
  await open("problems");
  const button = screen.getByRole("button", { name: "5 parse problems" });
  for (const action of ["Escape", "Close"]) {
    button.focus();
    fireEvent.click(button);
    const close = screen.getByRole("button", { name: "Close" });
    expect(document.activeElement).toBe(close);
    if (action === "Escape") fireEvent.keyDown(close, { key: "Escape" });
    else fireEvent.click(close);
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  }
});

test("the parse-problem list names each file and a row selects it", async () => {
  await open("problems");
  fireEvent.click(screen.getByRole("button", { name: "5 parse problems" }));
  const list = await screen.findByTestId("problems-list");
  expect(within(list).getAllByRole("listitem")).toHaveLength(5);
  expect(within(list).getByText("src/mod00/file-00000.rs")).toBeTruthy();
  fireEvent.click(within(list).getAllByRole("listitem")[2]!);
  await waitFor(async () => expect((await held.api.getSnapshot()).selection?.name).toBe("file-00002.rs"));
  // Escape closes it.
  fireEvent.keyDown(list, { key: "Escape" });
  expect(screen.queryByTestId("problems-list")).toBeNull();
});

test("a list of 50,000 rows draws fewer than 100 and follows the scroll", async () => {
  await open("problems-many");
  fireEvent.click(screen.getByRole("button", { name: "50,000 parse problems" }));
  const list = await screen.findByTestId("problems-list");
  expect(within(list).getAllByRole("listitem").length).toBeLessThan(100);
  expect(within(list).getByText("src/mod00/file-00000.rs")).toBeTruthy();
  act(() => {
    list.scrollTop = ROW_HEIGHT * 30_000;
    fireEvent.scroll(list);
  });
  expect(within(list).getAllByRole("listitem").length).toBeLessThan(100);
  expect(within(list).getByText("src/mod" + String(30_000 % 97).padStart(2, "0") + "/file-30000.rs")).toBeTruthy();
  const save = vi.spyOn(held.api, "exportList");
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export CSV" })); });
  const [table] = save.mock.calls[0];
  expect(table.name).toBe("parse-problems");
  expect(table.rows).toHaveLength(50_000);
  expect(table.rows[0]).toEqual(["src/mod00/file-00000.rs", "syntax errors"]);
});

test("a refresh removes export until the new problems arrive", async () => {
  await open("problems");
  fireEvent.click(screen.getByRole("button", { name: "5 parse problems" }));
  await screen.findByRole("button", { name: "Export CSV" });
  vi.spyOn(held.api, "listParseProblems").mockImplementation(() => new Promise<never>(() => {}));
  act(() => {
    const mirror = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...mirror, index: { ...mirror.index, parseProblems: 6 } } });
  });
  expect(screen.queryByRole("button", { name: "Export CSV" })).toBeNull();
});

test("the frame rate shows only when the shell sends it", async () => {
  await open("problems");
  expect(screen.queryByTestId("status-fps")).toBeNull();
  act(() => {
    atlasStore.setState((s) => ({ ...s, mirror: s.mirror && { ...s.mirror, frameRate: 59.6 } }));
  });
  expect(screen.getByTestId("status-fps").textContent).toBe("60 fps");
});

test("a SCIP index in use has its own line, with where the numbers come from (#457)", async () => {
  await open("scip");
  const scip = screen.getByTestId("status-scip");
  // Stale and empty documents are named in plain words (bug #565).
  expect(scip.textContent).toBe(
    "SCIP: 38 of 40 documents used, 2 skipped because the file changed after the index was made, 1 read but gave no exact connection; 1 file changed since, found by static analysis",
  );
  expect(scip.textContent).not.toMatch(/stale/);
  // No hover needed: no title, and the line is a tab stop for the keyboard.
  expect(scip.hasAttribute("title")).toBe(false);
  expect(scip.getAttribute("tabindex")).toBe("0");
  // The ready line and the file count stay whole, in a row of their own.
  expect(screen.getByTestId("status-text").textContent).toBe("Ready: 3 files");
  await act(async () => {
    await held.api.useScipIndex(null);
  });
  await waitFor(() => expect(screen.queryByTestId("status-scip")).toBeNull());
});

test("a refused SCIP index shows its whole reason, reachable by the keyboard (bug #565)", async () => {
  await open("scip");
  await act(async () => {
    await held.api.useScipIndex("/elsewhere/other.idx");
  });
  const scip = await screen.findByTestId("status-scip");
  expect(scip.textContent).toBe("SCIP not used: the SCIP index is refused: it was made for another repository");
  expect(scip.hasAttribute("title")).toBe(false);
  scip.focus();
  expect(document.activeElement).toBe(scip);
  expect(screen.getByTestId("status-text").textContent).toBe("Ready: 3 files");
});

test("no SCIP line without an index", async () => {
  await open("links");
  expect(screen.queryByTestId("status-scip")).toBeNull();
});
