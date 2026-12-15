// #587: in links-many the Cycles and Unused legends count what the tools and
// the status count: 27 files, 25 of them in rings, 1 unused.
import { expect, test } from "./fixtures";

test("the lens legends agree with the tools and the file count in links-many", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links-many");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Lenses" }).click();
  const panel = page.getByLabel("Tool panel");
  const classes = page
    .getByRole("group", { name: "Legend" })
    .getByRole("list", { name: "Classes" })
    .getByRole("listitem");
  await panel.getByRole("radio", { name: /Cycles/ }).click();
  await expect(classes).toHaveText(["Not in a cycle2 files", "In a cycle25 files"]);
  await panel.getByRole("radio", { name: /Unused/ }).click();
  await expect(classes).toHaveText(["In use25 files", "Possibly unused1 file", "Unused1 file"]);
});
