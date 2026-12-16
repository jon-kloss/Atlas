// The legend's first line while a set is lit (#348, usability ideas 5.4).
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { Highlight, LensInfo, Links } from "../../api/client";
import { api } from "../../api/client";
import { SMALL_NODES, mockLenses, SMALL_UNITS } from "../../api/mock/fixture";
import { atlasStore, connect } from "../../state/store";
import { Legend, LegendView } from "./Legend";

const structure: LensInfo = mockLenses(SMALL_UNITS)[0];
const lit = (over: Partial<Highlight> = {}): Highlight => ({
  label: "Search: database (topic)",
  lit: 38,
  districts: 3,
  notOnMap: 0,
  generation: 1,
  ...over,
});

beforeEach(() => {
  atlasStore.setState({ mirror: null });
});
afterEach(cleanup);

test("nothing is lit: no first line, but the live region is there to announce one", () => {
  const { container } = render(<LegendView lens={structure} active="structure" />);
  const live = container.querySelector('[aria-live="polite"]');
  expect(live).toBeTruthy();
  expect(live!.textContent).toBe("");
  expect(screen.queryByRole("button", { name: /clear/i })).toBeNull();
});

test("the first line says what is lit and what is dimmed, before the lens", () => {
  render(<LegendView lens={structure} active="structure" highlight={lit()} />);
  const legend = screen.getByRole("group", { name: "Legend" });
  const line = within(legend).getByTestId("legend-highlight");
  expect(line.textContent).toContain("Search: database (topic). Lit: 38 files in 3 districts. Dimmed: everything else.");
  // Before the lens title.
  const title = within(legend).getByText("Structure");
  expect(line.compareDocumentPosition(title) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const live = line.querySelector('[aria-live="polite"]');
  expect(live?.getAttribute("aria-atomic")).toBe("true");
  expect(live?.textContent).toContain("Lit: 38 files");
});

test("singular forms, thousands and the ids not on the map", () => {
  const { rerender } = render(
    <LegendView lens={structure} active="structure" highlight={lit({ lit: 1, districts: 1 })} />,
  );
  expect(screen.getByTestId("legend-highlight").textContent).toContain("Lit: 1 file in 1 district. Dimmed");
  rerender(<LegendView lens={structure} active="structure" highlight={lit({ lit: 2400, districts: 12, notOnMap: 2 })} />);
  expect(screen.getByTestId("legend-highlight").textContent).toContain(
    "Lit: 2,400 files in 12 districts, 2 not on the map. Dimmed: everything else.",
  );
});

test("the label is repository text: inserted as text, never as markup", () => {
  render(<LegendView lens={structure} active="structure" highlight={lit({ label: "Search: <b>x</b>" })} />);
  const line = screen.getByTestId("legend-highlight");
  expect(line.querySelector("b")).toBeNull();
  expect(line.textContent).toContain("Search: <b>x</b>.");
});

test("an empty label leaves no stray separator", () => {
  render(<LegendView lens={structure} active="structure" highlight={lit({ label: "" })} />);
  const text = screen.getByTestId("legend-highlight").textContent ?? "";
  expect(text.startsWith("Lit:")).toBe(true);
});

test("Clear has an accessible name and calls back", () => {
  const onClear = vi.fn();
  render(<LegendView lens={structure} active="structure" highlight={lit()} onClearHighlight={onClear} />);
  const button = screen.getByRole("button", { name: "Clear highlight" });
  expect(button.textContent).toBe("Clear");
  fireEvent.click(button);
  expect(onClear).toHaveBeenCalledTimes(1);
});

test("over the mock: lighting a set shows the line, Clear sends clear_highlight and the line goes", async () => {
  await connect(api, atlasStore);
  render(<Legend />);
  expect(screen.queryByRole("button", { name: "Clear highlight" })).toBeNull();
  await act(() => api.setHighlight("Search: lib", [SMALL_NODES[1].id, "00000000000fffff"]));
  await waitFor(() =>
    expect(screen.getByTestId("legend-highlight").textContent).toContain(
      "Search: lib. Lit: 1 file in 1 district, 1 not on the map.",
    ),
  );
  const clear = vi.spyOn(api, "clearHighlight");
  fireEvent.click(screen.getByRole("button", { name: "Clear highlight" }));
  expect(clear).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(screen.queryByRole("button", { name: "Clear highlight" })).toBeNull());
  expect(atlasStore.getState().mirror?.highlight).toBeNull();
  expect(screen.getByTestId("legend-highlight").textContent).toBe("");
});

test("without colours, the legend says why for the state of the index (#542)", () => {
  const none: LensInfo = { ...structure, scale: { kind: "none" } };
  const { rerender } = render(<LegendView lens={none} active="structure" phase="noRepo" />);
  expect(screen.getByText("Open a repository to see colours here.")).toBeTruthy();
  rerender(<LegendView lens={none} active="structure" phase="indexing" />);
  expect(screen.getByText("Colours appear when the index is ready.")).toBeTruthy();
  rerender(<LegendView lens={none} active="structure" phase="error" />);
  expect(screen.getByText(/^No colours: indexing stopped/)).toBeTruthy();
  expect(screen.queryByText("Colours appear when the index is ready.")).toBeNull();
});

// #522: a lit line adds height to a card of fixed height. The card scrolls, so
// everything it holds must still be there, in order, to scroll to. Layout is
// not drawn in jsdom: the clipping itself is covered by e2e/legend-clip.spec.ts.
test("lit: the line comes first and the lens, unit list and Shapes row are all still drawn", () => {
  const { container } = render(<LegendView lens={structure} active="structure" highlight={lit()} />);
  const legend = container.querySelector(".legend")!;
  const kids = [...legend.children];
  expect(kids[0].getAttribute("data-testid")).toBe("legend-highlight");
  expect(within(legend as HTMLElement).getByText("Structure")).toBeTruthy();
  expect(legend.querySelector(".legend-chips")).toBeTruthy();
  expect(legend.querySelector(".shape-key")).toBeTruthy();
});

const links = (phase: Links["phase"], measuresCurrent: boolean): Links => ({
  phase,
  measuresCurrent,
  generation: 1,
  nodes: [],
  more: false,
});

test("a lens built on the connections says when they are missing or stale (#444)", () => {
  const [, size, dependencies] = mockLenses(SMALL_UNITS);
  const { rerender } = render(<LegendView lens={dependencies} active="dependencies" links={links("off", false)} />);
  expect(screen.getByTestId("legend-connections").textContent).toMatch(/not available yet/);
  rerender(<LegendView lens={dependencies} active="dependencies" links={links("resolving", false)} />);
  expect(screen.getByTestId("legend-connections").textContent).toMatch(/being found/);
  rerender(<LegendView lens={dependencies} active="dependencies" links={links("updating", false)} />);
  expect(screen.getByTestId("legend-connections").textContent).toMatch(/before the last change/);
  rerender(<LegendView lens={dependencies} active="dependencies" links={links("ready", true)} />);
  expect(screen.queryByTestId("legend-connections")).toBeNull();
  // Size does not read the connections.
  rerender(<LegendView lens={size} active="size" links={links("off", false)} />);
  expect(screen.queryByTestId("legend-connections")).toBeNull();
});

test("class chips carry the class name and file count; the quiet class takes the theme's quiet colour", () => {
  const unused = mockLenses(SMALL_UNITS)[4];
  render(<LegendView lens={unused} active="unused" links={links("ready", true)} />);
  const list = screen.getByRole("list", { name: "Classes" });
  const items = within(list).getAllByRole("listitem");
  expect(items.map((li) => li.textContent)).toEqual(["In use109 files", "Possibly unused7 files", "Unused4 files"]);
  const swatches = items.map((li) => (li.querySelector(".legend-swatch") as HTMLElement).style.background);
  expect(swatches[0]).toBe("var(--ramp-low)");
  expect(swatches[2]).toMatch(/rgb\(213, 94, 0\)|#D55E00/i);
  expect(screen.getByText("Provisional until entry points exist (M3).")).toBeTruthy();
});
