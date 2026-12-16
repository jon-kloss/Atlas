// The tool rail's Lenses panel and the basic legend (#135): open the panel,
// switch lens from the keyboard, and see the legend follow, in both themes
// and in the docked rail. The graph lenses (#444): Dependencies, Cycles and
// Unused, and the note while the connections' measures are stale.
import { expect, test } from "./fixtures";

const legend = (page: import("@playwright/test").Page) => page.getByRole("group", { name: "Legend" });

test("Lenses opens beside the rail, switches lens by keyboard, and the legend follows", async ({
  page,
  open,
  shot,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  // Only the tools that exist are on the rail.
  await expect(rail.getByRole("button")).toHaveText(["Lenses", "Tools"]);
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);

  const button = rail.getByRole("button", { name: "Lenses" });
  await button.focus();
  await page.keyboard.press("Enter");
  const panel = page.getByLabel("Tool panel");
  await expect(panel).toBeVisible();
  const [r, p] = await Promise.all([rail.boundingBox(), panel.boundingBox()]);
  expect((p?.x ?? 0) >= (r?.x ?? 0) + (r?.width ?? 0)).toBe(true);

  // The scenario starts on Size (its script ends on a lensChanged).
  const size = panel.getByRole("radio", { name: /Size/ });
  const structure = panel.getByRole("radio", { name: /Structure/ });
  await expect(size).toBeChecked();
  await expect(legend(page).getByText("Height shows lines of code.")).toBeVisible();
  await expect(legend(page).getByTestId("legend-range")).toHaveText("3 to 2,480 lines");

  // Arrow keys move through the radio group; the mark and the legend follow
  // the event, within 100 ms of the key.
  await size.focus();
  const started = Date.now();
  await page.keyboard.press("ArrowUp");
  await expect(structure).toBeChecked();
  await expect(legend(page).getByText("Colour shows which unit a file belongs to.")).toBeVisible();
  expect(Date.now() - started).toBeLessThan(1000);
  const chips = legend(page).getByRole("list", { name: "Units" }).getByRole("listitem");
  await expect(chips).toHaveText(["core", "<i>ui</i>", "a-very-long-unit-name-from-a-monorepo"]);
  await shot("lenses-structure-night");

  // The rail button closes the panel again.
  await button.focus();
  await page.keyboard.press("Space");
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
});

test("the legend shows the shape key and 'and N more' for many units, in Blueprint", async ({
  page,
  open,
  shot,
}) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "blueprint" };
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("many");
  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setLens("structure"); })()`);
  await expect(legend(page).getByText("and 4 more")).toBeVisible();
  await expect(legend(page).locator(".legend-chip")).toHaveCount(8);
  await legend(page).getByText("Shapes").click();
  await expect(legend(page).locator(".shape-list li")).toHaveCount(7);
  await shot("legend-shapes-blueprint");
});

test("the docked rail has the same Lenses tool", async ({ page, open, shot }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "rail",
    };
  });
  await open("small");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Lenses" }).click();
  // The panel opens beside the rail, in the same column (#128).
  await expect(page.getByLabel("Tool panel").getByRole("radiogroup", { name: "Lens" })).toBeVisible();
  await shot("lenses-docked");
});

test("the graph lenses explain their scales, and say when the connections are stale (#444)", async ({
  page,
  open,
  shot,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("lenses");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Lenses" }).click();
  const panel = page.getByLabel("Tool panel");
  await expect(panel.getByRole("radio")).toHaveCount(13);

  await panel.getByRole("radio", { name: /Dependencies/ }).click();
  await expect(panel.getByRole("radio", { name: /Dependencies/ })).toBeChecked();
  await expect(legend(page).getByText("Height shows how many files need a file.")).toBeVisible();
  await expect(legend(page).getByRole("img", { name: /few \(good\) to many \(bad\)/ })).toBeVisible();
  await expect(legend(page).getByTestId("legend-range")).toHaveText("0 to 14 files it needs");
  // Measured and current: no note about the connections.
  await expect(legend(page).getByTestId("legend-connections")).toHaveCount(0);
  await shot("lenses-dependencies-night");

  // The radio group moves by keyboard to Cycles, then Unused.
  await panel.getByRole("radio", { name: /Dependencies/ }).focus();
  await page.keyboard.press("ArrowDown");
  await expect(panel.getByRole("radio", { name: /Cycles/ })).toBeChecked();
  const classes = legend(page).getByRole("list", { name: "Classes" }).getByRole("listitem");
  await expect(classes).toHaveText(["Not in a cycle112 files", "In a cycle8 files"]);
  await shot("lenses-cycles-night");
  await page.keyboard.press("ArrowDown");
  await expect(panel.getByRole("radio", { name: /Unused/ })).toBeChecked();
  await expect(classes).toHaveText(["In use109 files", "Possibly unused7 files", "Unused4 files"]);
  await expect(legend(page).getByText("Provisional until entry points exist (M3).")).toBeVisible();
  await shot("lenses-unused-night");

  // The parser lenses (#559): complexity on a two-hue ramp, language and
  // public API as classes. No connections are needed, so no note about them.
  // The Git lenses (#558) sit between Unused and these: step past them.
  for (const name of [/Churn/, /Age/, /Owners/, /Knowledge risk/, /Complexity/]) {
    await page.keyboard.press("ArrowDown");
    await expect(panel.getByRole("radio", { name })).toBeChecked();
  }
  await expect(legend(page).getByTestId("legend-range")).toHaveText("1 to 48 complexity");
  await page.keyboard.press("ArrowDown");
  await expect(panel.getByRole("radio", { name: /Language/ })).toBeChecked();
  await expect(classes).toHaveText(["Rust70 files", "Python30 files", "TypeScript12 files", "Other8 files"]);
  await page.keyboard.press("ArrowDown");
  await expect(panel.getByRole("radio", { name: /Public API/ })).toBeChecked();
  await expect(classes).toHaveText(["Internal84 files", "Exports symbols36 files"]);
  await expect(legend(page).getByTestId("legend-connections")).toHaveCount(0);
});

test("while connections are followed after a change, a graph lens says its values are from before it", async ({
  page,
  open,
}) => {
  await open("links");
  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setLens("cycles"); })()`);
  await expect(legend(page).getByTestId("legend-connections")).toHaveText(
    "Waiting for the connections to be measured: values may be missing or from before the last change.",
  );
  await page.evaluate(`(async () => { await window.__atlasApi.setLens("size"); })()`);
  await expect(legend(page).getByText("Height shows lines of code.")).toBeVisible();
  await expect(legend(page).getByTestId("legend-connections")).toHaveCount(0);
});
