// #587: the minimap canvas is a Tab stop only when it has a city to move,
//.
import { expect, test } from "./fixtures";

test("with no repository the minimap is not a Tab stop", async ({ page, open }) => {
  await open("empty");
  await expect(page.getByTestId("minimap").locator("canvas")).toHaveAttribute("tabindex", "-1");
});

test("with a city the minimap is a Tab stop", async ({ page, open }) => {
  await open("small");
  await expect(page.getByTestId("minimap").locator("canvas")).toHaveAttribute("tabindex", "0");
});
