import { expect, test } from "./fixtures";

test("Ask expands on the map, visits a file, and leaves global search separate", async ({ page, shot }) => {
  await page.setViewportSize({ width: 1024, height: 640 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const trigger = page.getByRole("button", { name: "Ask Atlas", exact: true });
  const panel = page.getByRole("region", { name: "Ask Atlas", exact: true });
  const input = panel.getByRole("textbox");
  const camera = () => canvas.evaluate(({ dataset: d }) => [d.x, d.z, d.zoom]);
  const home = await camera();
  await expect(trigger).toHaveAttribute("aria-expanded", "false");
  await expect(input).toHaveCount(0);
  await shot("ask-collapsed");
  await trigger.focus();
  await trigger.press("Enter");
  await expect(input).toBeFocused();
  await expect(panel).toContainText("Local index");
  await expect(panel).toBeInViewport({ ratio: 1 });
  const bounds = (await panel.boundingBox())!;
  const map = (await canvas.boundingBox())!;
  expect(bounds.x).toBeGreaterThan(map.x + map.width / 2);
  await shot("ask-expanded");
  await input.fill("Where is crates/cli/tests/args_binary.rs?");
  await input.press("Enter");
  const file = "crates/cli/tests/args_binary.rs";
  await expect(panel.locator(".bw-ask-context")).toContainText(file);
  await expect(panel.getByRole("status")).toContainText("Checked file paths");
  await expect.poll(camera).not.toEqual(home);
  await expect(page.locator(".bw-pane")).toHaveCount(0);
  await shot("ask-navigated");

  const selected = await camera();
  await input.fill("Where is args_binary.rs?");
  await input.press("Enter");
  await expect(panel.getByRole("status")).toContainText("matching file paths");
  await expect(panel.locator(".bw-row").nth(1)).toBeAttached();
  expect(await camera()).toEqual(selected);

  await input.press("Escape");
  await expect(panel).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search files/ });
  await expect(search).toBeFocused();
  await search.press("Escape");

  await page.getByRole("button", { name: "Light", exact: true }).click();
  await expect(page.getByRole("button", { name: "Dark", exact: true })).toBeVisible();
  await trigger.click();
  await expect(input).toBeFocused();
  await expect(panel).toBeInViewport({ ratio: 1 });
  await shot("ask-light-choices");
  await panel.locator(".bw-row").first().click();
  await expect(page.locator(".bw-pane")).toBeVisible();
  await expect(panel).toHaveCount(0);
});
