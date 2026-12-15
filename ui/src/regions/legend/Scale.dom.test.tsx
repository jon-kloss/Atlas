// The colour scale per scale kind (#560, SDD 9): real units, names with every
// colour, no markup from repository text.
import { afterEach, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { LensInfo, LensScale } from "../../api/client";
import { LegendView } from "./Legend";
import { MAX_CHIPS, ScaleView } from "./Scale";
import { WINDOW_CHOICES, WindowControl } from "./WindowControl";

afterEach(cleanup);

const lens = (scale: LensScale): LensInfo => ({
  id: "size",
  name: "Size",
  colourMeans: "Colour means.",
  heightMeans: "Height means.",
  note: null,
  usesConnections: false,
  history: "none",
  scale,
});

function draw(scale: LensScale) {
  return render(<ScaleView scale={scale} lens={lens(scale)} />);
}

test("none: says colours come with the index", () => {
  draw({ kind: "none" });
  expect(screen.getByText("Colours appear when the index is ready.")).toBeTruthy();
});

test("sequential: a bar with the real range and unit", () => {
  draw({ kind: "sequential", min: 3, max: 2480, unit: "lines" });
  expect(screen.getByTestId("legend-range").textContent).toBe("3 to 2,480 lines");
  expect(screen.getByRole("img", { name: "Colour scale in lines, Fewer to More" })).toBeTruthy();
  expect(document.querySelector(".is-two-hue")).toBeNull();
});

test("sequential: a missing end is a question mark, not a number", () => {
  draw({ kind: "sequential", min: null, max: null, unit: "lines" });
  expect(screen.getByTestId("legend-range").textContent).toBe("? to ? lines");
});

test("twoHue: a bar with a good and a bad end", () => {
  draw({ kind: "twoHue", min: 0, max: 14, unit: "files it needs" });
  expect(screen.getByRole("img", { name: /few \(good\) to many \(bad\)/ })).toBeTruthy();
  expect(document.querySelector(".is-two-hue")).toBeTruthy();
  expect(screen.getByTestId("legend-range").textContent).toBe("0 to 14 files it needs");
});

test("classes: every class has a name and a count", () => {
  draw({
    kind: "classes",
    classes: [
      { name: "In use", colour: null, files: 1 },
      { name: "Unused", colour: "#D55E00", files: 1200 },
    ],
  });
  const list = screen.getByRole("list", { name: "Classes" });
  const items = within(list).getAllByRole("listitem");
  expect(items[0].textContent).toBe("In use1 file");
  expect(items[1].textContent).toBe("Unused1,200 files");
});

test("categorical: chips are capped with an and-more line, names are text", () => {
  const entries = Array.from({ length: MAX_CHIPS + 3 }, (_, i) => ({ name: i === 0 ? "<b>core</b>" : `unit-${i}` }));
  draw({ kind: "categorical", entries, more: 2 });
  const list = screen.getByRole("list", { name: "Units" });
  expect(within(list).getByText("<b>core</b>")).toBeTruthy();
  expect(list.querySelector("b")).toBeNull();
  expect(within(list).getByText("and 5 more")).toBeTruthy();
});

test("the legend shows the lens name, what colour and height mean, and the scale", () => {
  render(<LegendView lens={lens({ kind: "sequential", min: 1, max: 9, unit: "lines" })} active="size" />);
  const legend = screen.getByRole("group", { name: "Legend" });
  expect(within(legend).getByText("Size")).toBeTruthy();
  expect(within(legend).getByText("Colour means.")).toBeTruthy();
  expect(within(legend).getByText("Height means.")).toBeTruthy();
  expect(within(legend).getByTestId("legend-range").textContent).toBe("1 to 9 lines");
});

test("the time window shows only when the legend is given one", () => {
  const scale: LensScale = { kind: "sequential", min: 1, max: 9, unit: "commits" };
  const { rerender } = render(<LegendView lens={lens(scale)} active="size" />);
  expect(screen.queryByTestId("legend-window")).toBeNull();
  const onChange = vi.fn();
  rerender(<LegendView lens={lens(scale)} active="size" timeWindow={{ value: "days90", onChange }} />);
  expect(screen.getByTestId("legend-window")).toBeTruthy();
});

test("the window control: four choices, the current one pressed, a click changes it", () => {
  const onChange = vi.fn();
  render(<WindowControl value="days90" onChange={onChange} />);
  const buttons = screen.getAllByRole("button");
  expect(buttons.map((b) => b.textContent)).toEqual(["Last 30 days", "Last 90 days", "Last 365 days", "All time"]);
  expect(WINDOW_CHOICES).toHaveLength(4);
  expect(screen.getByRole("button", { name: "Last 90 days" }).getAttribute("aria-pressed")).toBe("true");
  expect(screen.getByRole("button", { name: "All time" }).getAttribute("aria-pressed")).toBe("false");
  fireEvent.click(screen.getByRole("button", { name: "Last 90 days" }));
  expect(onChange).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "All time" }));
  expect(onChange).toHaveBeenCalledWith("all");
});
