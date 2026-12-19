import { expect, test } from "@playwright/test";
import { createServer } from "vite";
import { display, fixture, group, neighbours, pair, preview } from "./trail-prototype/fixture";
import { ribbons } from "../src/workspace/scenePlan";

test("known sites stay directed and distinct on both maps", () => {
  for (const large of [false, true]) {
    const graph = fixture(large);
    expect(graph.city.blocks.length).toBe(large ? 65536 : 8);
    const links = neighbours(graph, graph.initial, false, false);
    expect(links.incoming.map(s => [s.from.file.id, s.line])).toEqual([["0", 8], ["4", 9]]);
    expect(links.outgoing.map(s => [s.to.file.id, s.to.symbol, s.line, s.column])).toEqual([
      ["2", "save", 14, 6], ["2", "save", 14, 19], ["3", "save", 17, 8],
    ]);
    for (const site of links.outgoing) expect(site.code.slice(site.column - 1)).toMatch(/^save\(/);
    const all = neighbours(graph, graph.initial, true, false);
    expect(all.outgoing.map(s => s.confidence)).toEqual(["exact", "exact", "likely", "possible"]);
    const store = neighbours(graph, { service: "Store" }, false, false);
    const billing = store.outgoing.filter(s => s.to.file.service === "Billing");
    expect(group(billing, pair).map(([, rows]) => rows.length)).toEqual([2, 1, 1, 1]);
    expect(billing.at(-1)?.to.symbol).toBeUndefined();
    expect(billing.at(-1)?.kind).toBe("Imports");
    expect(store.incoming.map(s => s.from.file.id)).toEqual(["2"]);
    if (large) {
      const file = { file: graph.initial.file };
      const fan = neighbours(graph, file, false, false);
      expect(fan.outgoing.length).toBe(260);
      expect(preview(fan.outgoing, "outgoing", "File", 5).map(s => s.to.file.id))
        .toEqual(["10", "11", "12", "13", "14"]);
      const lines = ribbons(graph.city, display(file, fan, false));
      expect(lines.length).toBeLessThanOrEqual(150);
      expect(lines.some(line => line.bundle)).toBe(true);
      const hub = { file: graph.files[7] };
      expect(neighbours(graph, hub, false, false).hidden).toBe(4096);
      expect(neighbours(graph, hub, false, true).incoming.length).toBe(4096);
      expect(fixture(true).sites).toEqual(graph.sites);
    }
  }
});

test("explore a fork, reverse, cycle and drill down without shipping a new route", async ({ page }, info) => {
  test.setTimeout(90_000);
  // The regular preview deliberately has no prototype entry.
  const server = await createServer({
    configFile: false, server: { port: 0, host: "127.0.0.1" },
    optimizeDeps: { entries: ["e2e/trail-prototype/index.html"] },
  });
  try {
    await server.listen();
    await page.goto(server.resolvedUrls!.local[0] + "e2e/trail-prototype/");
    const button = (name: string) => page.getByRole("button", { name, exact: true });
    const out = page.getByRole("region", { name: "outgoing" });
    const incoming = page.getByRole("region", { name: "incoming" });
    const heading = page.locator("h1");
    const shot = async (name: string) => {
      await info.attach(name, { body: await page.screenshot(), contentType: "image/png" });
    };
    await expect(heading).toHaveText("cart/order.rs#submit");
    const map = page.getByLabel("Interactive file blocks");
    await expect(map).toBeVisible();
    await expect(map).toHaveAttribute("data-incoming", "2");
    await expect(map).toHaveAttribute("data-outgoing", "2");
    await expect(page.locator(".block-labels button").first()).toBeVisible();
    expect(await page.evaluate(() => matchMedia("(prefers-reduced-motion: reduce)").matches)).toBe(true);
    await expect(out.locator("article")).toHaveCount(3);
    await shot("beside-blocks");
    await button("Source 8:8").click();
    await expect(page.locator("dialog mark")).toHaveText("submit");
    await button("Close source").click();
    await page.getByLabel("Possible").check();
    await expect(out.locator('[data-confidence="possible"]')).toHaveCount(1);
    await page.getByLabel("Possible").uncheck();
    await button("Source 14:19").click();
    await expect(page.locator("dialog mark")).toHaveText("save");
    await expect(page.locator("dialog")).toContainText("cart/order.rs · 14:19");
    await shot("second-call");
    await page.keyboard.press("Escape");
    await expect(page.locator("dialog")).not.toBeVisible();

    await button("Zoom in").click();
    await expect(map).toHaveAttribute("data-zoom", "1.4");
    const camera = () => map.evaluate(el => ["x", "z", "zoom"].map(k => el.getAttribute("data-" + k)));
    const before = await camera();
    await page.keyboard.press("2");
    await expect(button("3D")).toBeVisible();
    await out.getByText("Follow downstream").first().press("Enter");
    await expect(heading).toBeFocused();
    await expect(heading).toHaveText("cards/charge.rs#save");
    await button("3D").click();
    await button("Follow downstream").click();
    await expect(heading).toHaveText("events/retry.rs#retry");
    const history = page.getByRole("navigation");
    await page.getByLabel("Group by").selectOption("Service");
    await expect(history).toContainText(/1 · Store.*2 · Billing.*3 · Store/);
    await page.getByLabel("Group by").selectOption("Method");
    await expect(history).toContainText(/order.rs#submit.*charge.rs#save.*retry.rs#retry/);
    await expect(button("Last site · cards/charge.rs:28:1")).toBeVisible();
    await expect(out).toContainText("Recursive call");
    await out.getByText("Return to step 1").click();
    await expect(button("3D")).toBeVisible();
    await expect.poll(camera).toEqual(before);
    await page.keyboard.press("Alt+ArrowRight");
    await expect(heading).toHaveText("cards/charge.rs#save");
    await button("Back").click();
    await out.getByText("Follow downstream").last().click();
    await expect(heading).toHaveText("books/ledger.rs#save");
    await expect(button("Forward")).toBeDisabled();
    await button("Back").click();
    await incoming.getByText("Follow upstream").first().click();
    await expect(heading).toHaveText("web/request.rs#handle");
    await button("Back").click();

    await page.locator(".switch").press("ArrowRight");
    await expect(page).toHaveURL(/variant=flow/);
    await shot("focused-flow");
    await page.getByLabel("Start at").selectOption({ label: "Service · Store" });
    await out.locator("summary").filter({ hasText: "Billing" }).click();
    await expect(out).toContainText("4 pairs · 5 refs");
    await out.locator("summary").filter({ hasText: "cards/driver.rs" }).click();
    await expect(out.getByText(/File-level only/)).toBeVisible();
    await button("Source 2:12").click();
    await expect(page.locator("dialog mark")).toHaveText("driver");
    await button("Close source").click();
    await out.getByText("Follow downstream").filter({ visible: true }).click();
    await expect(page.getByText(/Missing symbol/)).toBeVisible();
    expect(await page.locator(".current").evaluate(el => getComputedStyle(el, "::after").content)).toBe("none");
    await page.getByLabel("Group by").selectOption("Method");
    await expect(page.getByRole("navigation")).toContainText("cards/driver.rs");
    await button("Collapse to here").click();
    await expect(button("Back")).toBeDisabled();

    await button("8 files ⇄").click();
    const search = page.getByLabel("Filter origins");
    await search.fill("f65535.rs");
    await search.press("Enter");
    await expect(heading).toHaveText("src/group2047/f65535.rs");
    await search.fill("src/group1");
    await page.getByLabel("Start at").selectOption({ label: "Module · src/group1" });
    await expect(heading).toHaveText("src/group1");
    await search.fill("src/group2047");
    await page.getByLabel("Start at").selectOption({ label: "Module · src/group2047" });
    await expect(heading).toHaveText("src/group2047");
    await page.getByLabel("Start at").selectOption({ label: "File · src/group1/f1.rs" });
    await page.locator(".switch").click();
    await expect(page.locator(".block-labels button").first()).toBeVisible();
    await expect(out).toContainText("260 refs");
    await expect(out.locator("summary")).toHaveCount(5);
    await out.getByText("Show more").click();
    await expect(out).toContainText("6–10 of 259");
    await expect(page.locator(".ribbon-count")).toHaveText("7 ribbons");
    await button("Fit map").click();
    await expect(map).toHaveAttribute("data-zoom", "1");
    await expect(map).toHaveAttribute("data-ribbons", "7");
    const costs = await map.evaluate(el => Object.fromEntries(["buildings", "labels", "ribbons"]
      .map(key => [key, Number(el.getAttribute("data-" + key))])));
    expect(costs.buildings).toBeGreaterThan(0);
    expect(costs.buildings).toBeLessThanOrEqual(4000);
    expect(costs.labels).toBeLessThanOrEqual(60);
    expect(costs.ribbons).toBeGreaterThan(0);
    expect(costs.ribbons).toBeLessThanOrEqual(150);
    await info.attach("large-frame.json", { body: JSON.stringify(costs), contentType: "application/json" });
    await shot("large-map");
    await button("Show all (cap 150)").click();
    await expect(map).toHaveAttribute("data-ribbons", "150");
    await button("Preview page").click();
    await expect(map).toHaveAttribute("data-ribbons", "7");
    await page.getByLabel("Start at").selectOption({ label: "File · src/group7/f7.rs" });
    await button("Show hub · 4096").click();
    await expect(incoming).toContainText("4096 refs");
    await expect(incoming.locator("summary")).toHaveCount(5);
  } finally {
    await server.close();
  }
});
