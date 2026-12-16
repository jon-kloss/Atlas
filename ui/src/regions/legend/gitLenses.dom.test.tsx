// The Git lenses in the legend (#558): invented authors only (personal data,
// docs/plan/m2-interface.md), the history note, and the time window's state
// for the control story 17 (#560) builds.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { History } from "../../api/client";
import { api } from "../../api/client";
import { mockGitLenses } from "../../api/mock/fixture";
import { atlasStore, connect } from "../../state/store";
import { Legend, LegendView } from "./Legend";

const [churn, , owners, risk] = mockGitLenses(true);
const history = (over: Partial<History> = {}): History => ({
  phase: "ready",
  commits: 120,
  blameDone: 40,
  blameTotal: 40,
  complete: true,
  oldestTime: null,
  generation: 1,
  ...over,
});

beforeEach(() => {
  atlasStore.setState({ mirror: null });
});
afterEach(cleanup);

test("Owners names its authors as text, with the others and the files not blamed", () => {
  render(<LegendView lens={owners} active="owners" history={history()} git="full" />);
  const legend = screen.getByRole("group", { name: "Legend" });
  for (const name of ["Author A", "Author B", "Author C", "Others", "Not blamed"]) {
    expect(within(legend).getByText(name, { exact: false })).toBeTruthy();
  }
  expect(legend.textContent).toContain("the time window does not apply");
  expect(legend.textContent).not.toContain("@");
  expect(screen.queryByTestId("legend-history")).toBeNull();
});

test("a Git lens says when there is no history, while blame is read, and for a shallow clone", () => {
  const { rerender } = render(<LegendView lens={churn} active="churn" history={history({ phase: "noGit" })} git="none" />);
  expect(screen.getByTestId("legend-history").textContent).toMatch(/^Needs git history/);
  rerender(
    <LegendView lens={risk} active="knowledgeRisk" history={history({ phase: "blaming", blameDone: 3, blameTotal: 9 })} git="full" />,
  );
  expect(screen.getByTestId("legend-history").textContent).toBe("Reading who wrote each line: 3 of 9 files so far.");
  rerender(
    <LegendView lens={churn} active="churn" history={history({ complete: false, oldestTime: 1_600_000_000 })} git="shallow" />,
  );
  expect(screen.getByTestId("legend-history").textContent).toContain("History goes back to 2020-09-13");
});

test("over the mock: the time window is state, and switching it fetches the lenses again", async () => {
  await connect(api, atlasStore);
  const list = vi.spyOn(api, "listLenses");
  render(<Legend />);
  await act(() => api.setLens("churn"));
  await waitFor(() => expect(screen.getByText("Churn")).toBeTruthy());
  expect(atlasStore.getState().mirror?.timeWindow).toBe("days90");
  // The control (#560) shows for Churn and follows the state.
  const control = await screen.findByTestId("legend-window");
  expect(within(control).getByRole("button", { name: "Last 90 days" }).getAttribute("aria-pressed")).toBe("true");
  const before = list.mock.calls.length;
  await act(() => api.setTimeWindow("all"));
  await waitFor(() => expect(atlasStore.getState().mirror?.timeWindow).toBe("all"));
  await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(before));
  await waitFor(() =>
    expect(within(screen.getByTestId("legend-window")).getByRole("button", { name: "All time" }).getAttribute("aria-pressed")).toBe("true"),
  );
  // A click on a choice asks the backend for it.
  fireEvent.click(within(screen.getByTestId("legend-window")).getByRole("button", { name: "Last 30 days" }));
  await waitFor(() => expect(atlasStore.getState().mirror?.timeWindow).toBe("days30"));
  // Size reads no history: no control.
  await act(() => api.setLens("size"));
  await waitFor(() => expect(screen.queryByTestId("legend-window")).toBeNull());
});
