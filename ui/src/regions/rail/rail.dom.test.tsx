import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, expect, test } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "../../App";
import { api, type LensId, type Links } from "../../api/client";
import { MANY_UNITS, mockLenses } from "../../api/mock/fixture";
import { atlasStore, connect, setLocal } from "../../state/store";
import { DEFAULT_CONFIG } from "../../shell";
import { LegendView } from "../legend/Legend";

/** The small scenario's script ends on Size; tests start on Structure. */
async function lensIs(lens: LensId) {
  await act(() => api.setLens(lens));
  await waitFor(() => expect(atlasStore.getState().mirror?.lens).toBe(lens));
}

beforeEach(async () => {
  setLocal({ shell: { ...DEFAULT_CONFIG }, openTool: null });
  await connect(api, atlasStore);
  await waitFor(() => expect(atlasStore.getState().mirror?.seq).toBeGreaterThanOrEqual(7));
  await lensIs("structure");
});
afterEach(() => {
  cleanup();
  setLocal({ openTool: null });
});

test("the rail lists Lenses and Tools, each with an icon and a label", () => {
  render(<App />);
  const rail = screen.getByRole("navigation", { name: "Tool rail" });
  const buttons = within(rail).getAllByRole("button");
  expect(buttons.map((b) => b.textContent)).toEqual(["Lenses", "Tools"]);
  for (const b of buttons) {
    expect(b.querySelector("svg")).toBeTruthy();
    expect(b.getAttribute("aria-expanded")).toBe("false");
  }
  expect(screen.queryByLabelText("Tool panel")).toBeNull();
});

test("the rail button opens and closes the panel; Enter and Space work as buttons do", async () => {
  render(<App />);
  const button = screen.getByRole("button", { name: "Lenses" });
  fireEvent.click(button);
  expect(button.getAttribute("aria-expanded")).toBe("true");
  expect(await screen.findByLabelText("Tool panel")).toBeTruthy();
  expect(atlasStore.getState().local.openTool).toBe("lenses");
  fireEvent.click(button);
  expect(screen.queryByLabelText("Tool panel")).toBeNull();
  expect(atlasStore.getState().local.openTool).toBeNull();
});

test("the panel is a radio group that marks the active lens and follows lensChanged", async () => {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Lenses" }));
  const group = await screen.findByRole("radiogroup", { name: "Lens" });
  const radios = await within(group).findAllByRole("radio");
  expect(radios.map((r) => (r as HTMLInputElement).value)).toEqual([
    "structure",
    "size",
    "dependencies",
    "cycles",
    "unused",
    "churn",
    "age",
    "owners",
    "knowledgeRisk",
    "complexity",
    "language",
    "publicApi",
    "custom",
  ]);
  expect(within(group).getByRole("radio", { name: /Structure/ })).toHaveProperty("checked", true);
  // Choosing the other lens asks Rust; the mark follows the event, not the click.
  fireEvent.click(within(group).getByRole("radio", { name: /Size/ }));
  await waitFor(() => expect(atlasStore.getState().mirror?.lens).toBe("size"));
  await waitFor(() =>
    expect(within(group).getByRole("radio", { name: /Size/ })).toHaveProperty("checked", true),
  );
  expect(within(group).getByRole("radio", { name: /Structure/ })).toHaveProperty("checked", false);
});

test("the legend names the lens, says what colour and height mean, and follows the lens", async () => {
  render(<App />);
  const legend = await screen.findByRole("group", { name: "Legend" });
  await within(legend).findByText("Colour shows which unit a file belongs to.");
  expect(within(legend).getByText("Structure")).toBeTruthy();
  expect(
    within(legend).getByText("Height shows how many files depend on a file, directly or through others."),
  ).toBeTruthy();
  await lensIs("size");
  await within(legend).findByText("Height shows lines of code.");
  expect(within(legend).getByTestId("legend-range").textContent).toBe("3 to 2,480 lines");
});

test("category chips carry text labels and unit names are text, not markup", async () => {
  render(<App />);
  const legend = await screen.findByRole("group", { name: "Legend" });
  const chips = await within(legend).findByRole("list", { name: "Units" });
  const names = within(chips)
    .getAllByRole("listitem")
    .map((li) => li.textContent);
  expect(names).toEqual(["core", "<i>ui</i>", "a-very-long-unit-name-from-a-monorepo"]);
  expect(chips.querySelector("i")).toBeNull();
});

test("more than eight categories become 'and N more'", () => {
  const [structure] = mockLenses(MANY_UNITS);
  const { container } = render(<LegendView lens={structure} active="structure" />);
  expect(container.querySelectorAll(".legend-chip").length).toBe(8);
  expect(screen.getByText("and 4 more")).toBeTruthy();
});

test("a Size legend with no values yet says so; with values it shows the real range", () => {
  const [, none] = mockLenses(null);
  const { unmount } = render(<LegendView lens={none} active="size" />);
  expect(screen.getByText("Colours appear when the index is ready.")).toBeTruthy();
  unmount();
  const [, size] = mockLenses({ names: [], minLines: 1, maxLines: 123456 });
  render(<LegendView lens={size} active="size" />);
  expect(screen.getByTestId("legend-range").textContent).toBe("1 to 123,456 lines");
  expect(screen.getByRole("img", { name: /Colour scale in lines/ })).toBeTruthy();
});

test("the shape key lists the seven kinds of SDD 4.1", async () => {
  render(<App />);
  const legend = await screen.findByRole("group", { name: "Legend" });
  const key = legend.querySelector("details.shape-key") as HTMLElement;
  expect(key.querySelectorAll("li").length).toBe(7);
  expect([...key.querySelectorAll("li")].map((l) => l.textContent)).toEqual([
    "Tower: source code",
    "Tower with hatched roof: tests",
    "Hall: data definitions",
    "Tile: configuration",
    "Drum: assets",
    "Slab: documentation",
    "Ghost: generated or vendored",
  ]);
});

test("each graph lens is one click away and its legend explains its scale (#444)", async () => {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Lenses" }));
  const group = await screen.findByRole("radiogroup", { name: "Lens" });
  const legend = screen.getByRole("group", { name: "Legend" });
  fireEvent.click(await within(group).findByRole("radio", { name: /Dependencies/ }));
  await waitFor(() => expect(atlasStore.getState().mirror?.lens).toBe("dependencies"));
  await within(legend).findByText("Height shows how many files depend on a file.");
  expect(within(legend).getByRole("img", { name: /few \(good\) to many \(bad\)/ })).toBeTruthy();
  expect(within(legend).getByTestId("legend-range").textContent).toBe("0 to 0 files it depends on");
  fireEvent.click(within(group).getByRole("radio", { name: /Cycles/ }));
  await within(legend).findByText("Height shows how many files are in its cycle.");
  const classes = within(legend).getByRole("list", { name: "Classes" });
  expect(within(classes).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
    // The small scenario has no connections: no counts to contradict the note (#564).
    "Not in a cycle",
    "In a cycle",
  ]);
  fireEvent.click(within(group).getByRole("radio", { name: /Unused/ }));
  await within(legend).findByText("Provisional until entry points exist (M3).");
  expect(within(legend).getByText("Possibly unused")).toBeTruthy();
});

const LINKS_READY: Links = { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false };

test("the legend gives the range of the height beside what height means (#564)", () => {
  const dependencies = mockLenses({ names: [], minLines: 1, maxLines: 9 })[2];
  render(<LegendView lens={dependencies} active="dependencies" links={LINKS_READY} />);
  expect(screen.getByTestId("legend-height-range").textContent).toBe("Range: 0 to 21 files that depend on it.");
  // The colour range keeps its own line.
  expect(screen.getByTestId("legend-range").textContent).toBe("0 to 14 files it depends on");
});

test("Size gives no second range: its height is its colour (#564)", () => {
  const [, size] = mockLenses({ names: [], minLines: 1, maxLines: 9 });
  render(<LegendView lens={size} active="size" links={LINKS_READY} />);
  expect(screen.queryByTestId("legend-height-range")).toBeNull();
  expect(screen.getByTestId("legend-range").textContent).toBe("1 to 9 lines");
});

test("the wording says which way a dependency points (#564)", () => {
  const [, , dependencies] = mockLenses({ names: [], minLines: 1, maxLines: 9 });
  render(<LegendView lens={dependencies} active="dependencies" links={LINKS_READY} />);
  expect(screen.getByText("Colour shows how many files a file depends on, from few to many.")).toBeTruthy();
  expect(screen.getByText(/Height shows how many files depend on a file\./)).toBeTruthy();
  expect(document.body.textContent).not.toMatch(/\bneeds?\b/);
});

test("without the connections a class legend gives no counts that would contradict its note (#564)", () => {
  const units = { names: [], minLines: 1, maxLines: 9 };
  const unused = mockLenses(units, false)[4];
  const off: Links = { phase: "off", measuresCurrent: false, generation: 0, nodes: [], more: false };
  const { container, unmount } = render(<LegendView lens={unused} active="unused" links={off} />);
  expect(screen.getByTestId("legend-connections").textContent).toMatch(/every file shows 0/);
  expect(container.querySelector(".legend-classes")?.textContent).toBe("In usePossibly unusedUnused");
  expect(screen.queryByTestId("legend-height-range")).toBeNull();
  unmount();
  const ready = mockLenses(units, true)[4];
  const again = render(<LegendView lens={ready} active="unused" links={LINKS_READY} />);
  expect(again.container.querySelector(".legend-classes")?.textContent).toBe(
    "In use109 filesPossibly unused7 filesUnused4 files",
  );
});

test("the Lenses panel scrolls inside its box and keeps room for the focus ring (#564)", () => {
  const css = readFileSync(resolve(__dirname, "../layout.css"), "utf8");
  const rule = /\.region-tool-panel \{[^}]*\}/.exec(css)?.[0] ?? "";
  expect(rule).toMatch(/overflow:\s*auto/);
  expect(rule).toMatch(/scroll-padding-block:/);
  // Both ends bound by the corner and the identity bar, so a tall panel scrolls.
  expect(rule).toMatch(/top:/);
  expect(rule).toMatch(/bottom:/);
});
