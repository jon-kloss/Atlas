// Floating cards never cut their content off (#522): the legend with a lit
// line, and the Tools panel with a blast radius answer, either fit or scroll
// inside with a scrollbar the person can see, and the last line is reachable.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

// The headless default hides scrollbars; the cue is what a person sees.
test.use({ launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

const sizes = [
  { width: 1280, height: 800 },
  { width: 1024, height: 700 },
  { width: 1024, height: 640 },
  { width: 2560, height: 1440 },
] as const;
const themes = ["night", "blueprint"] as const;

async function setTheme(page: Page, theme: string) {
  await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
}

/** Whether the last child of `card` can be scrolled fully into the card's box, and the cue shown. */
async function reach(page: Page, card: string, last: string) {
  return page.locator(card).first().evaluate(
    (el, lastSel) => {
      const host = el as HTMLElement;
      const tail = host.querySelector<HTMLElement>(lastSel)!;
      const overflows = host.scrollHeight > host.clientHeight;
      host.scrollTop = host.scrollHeight;
      const box = tail.getBoundingClientRect();
      const hb = host.getBoundingClientRect();
      return {
        overflows,
        gutter: host.offsetWidth - host.clientWidth - parseFloat(getComputedStyle(host).borderLeftWidth) - parseFloat(getComputedStyle(host).borderRightWidth),
        reachable: box.bottom <= hb.bottom + 0.5 && box.top >= hb.top - 0.5,
      };
    },
    last,
  );
}

for (const size of sizes) {
  for (const theme of themes) {
    test(`legend with a lit line: nothing is cut off, ${size.width}x${size.height} ${theme}`, async ({ page, open }, info) => {
      await page.setViewportSize(size);
      await open("highlight");
      await setTheme(page, theme);
      await expect(page.getByTestId("legend-highlight")).toContainText("Lit: 12 files");
      const m = await reach(page, '[data-region="map-corner"]', ".shape-key, [data-testid='shape-key']");
      expect(m.reachable, "the Shapes row can be brought fully into view").toBe(true);
      if (m.overflows) expect(m.gutter, "a scrollbar the person can see").toBeGreaterThanOrEqual(8);
      await page.screenshot({ path: info.outputPath(`legend-lit-${size.width}x${size.height}-${theme}.png`) });
    });
  }
}

for (const size of sizes) {
  test(`Tools panel with a blast radius answer: last row reachable, ${size.width}x${size.height}`, async ({ page, open }, info) => {
    await page.setViewportSize(size);
    await open("links");
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
    await panel.getByRole("checkbox", { name: "Include Possible connections" }).check();
    await expect(panel.getByTestId("blast-answer")).toBeVisible();
    await expect(panel.locator("[data-testid='blast-answer'] > :last-child")).toBeVisible();
    const m = await reach(page, '[data-region="tool-panel"]', "[data-testid='blast-answer'] > :last-child");
    expect(m.reachable, "the last row of the answer can be brought into view").toBe(true);
    if (m.overflows) expect(m.gutter, "a scrollbar the person can see").toBeGreaterThanOrEqual(8);
    await page.screenshot({ path: info.outputPath(`tools-blast-${size.width}x${size.height}.png`) });
  });
}

for (const theme of themes) {
  test(`a card with more behind it shows a shadow on that edge only, ${theme}`, async ({ page, open }, info) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await open("highlight");
    await setTheme(page, theme);
    const corner = page.locator('[data-region="map-corner"]');
    await expect(page.getByTestId("legend-highlight")).toContainText("Lit: 12 files");
    expect(await corner.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    // The cue is a background image: none while nothing lies beyond the edge.
    const layers = () => corner.evaluate((el) => ({
      image: getComputedStyle(el).backgroundImage,
      above: (el as HTMLElement).dataset.moreAbove,
      below: (el as HTMLElement).dataset.moreBelow,
    }));
    await corner.evaluate((el) => (el.scrollTop = 0));
    await expect.poll(async () => (await layers()).below).toBe("true");
    let l = await layers();
    expect(l.above).toBe("false");
    expect(l.image).toContain("radial-gradient");
    await corner.evaluate((el) => (el.scrollTop = el.scrollHeight));
    await expect.poll(async () => (await layers()).above).toBe("true");
    l = await layers();
    expect(l.below).toBe("false");
    expect(l.image).toContain("radial-gradient");
    await page.screenshot({ path: info.outputPath(`cue-${theme}.png`) });
  });
}

// Issue #522 comment: the lit line of a blast radius wraps to three lines.
for (const size of [{ width: 1280, height: 800 }, { width: 1024, height: 640 }] as const) {
  test(`blast radius lit with Tools open: legend and panel both reachable, ${size.width}x${size.height}`, async ({ page, open }, info) => {
    await page.setViewportSize(size);
    await open("links");
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
    await panel.getByRole("checkbox", { name: "Include Possible connections" }).check();
    await expect(panel.getByTestId("blast-answer")).toBeVisible();
    await expect(page.getByTestId("legend-highlight")).toContainText("Blast radius");
    const legend = await reach(page, '[data-region="map-corner"]', ".shape-key");
    expect(legend.reachable, "the Shapes row can be brought fully into view").toBe(true);
    if (legend.overflows) expect(legend.gutter).toBeGreaterThanOrEqual(8);
    // Both ends of the panel: the Depth control at the top and the answer at the bottom.
    const ends = await panel.evaluate((el) => {
      const host = el as HTMLElement;
      const inView = (t: Element) => {
        const b = t.getBoundingClientRect();
        const h = host.getBoundingClientRect();
        return b.top >= h.top - 0.5 && b.bottom <= h.bottom + 0.5;
      };
      const depth = host.querySelector(".depth-control");
      // Bring the control to the top edge by scrolling: it must fit the panel then.
      if (depth) host.scrollTop += depth.getBoundingClientRect().top - host.getBoundingClientRect().top;
      const top = depth ? inView(depth) : false;
      host.scrollTop = host.scrollHeight;
      const answer = host.querySelector("[data-testid='blast-answer'] > :last-child");
      return { top, bottom: answer ? inView(answer) : false };
    });
    expect(ends.top, "the Depth control can be scrolled fully into view").toBe(true);
    expect(ends.bottom, "the answer's last row is fully in view at the bottom").toBe(true);
    await page.screenshot({ path: info.outputPath(`blast-lit-${size.width}x${size.height}.png`) });
  });
}

/** Scrolls the card to its end and says whether its deepest last element is fully inside it. */
async function endReachable(page: Page, card: string) {
  return page.locator(card).first().evaluate((el) => {
    const host = el as HTMLElement;
    let leaf: Element = host;
    // The deepest last element that is drawn (a closed <details> hides its list).
    while (leaf.lastElementChild && leaf.lastElementChild.getBoundingClientRect().height > 0) {
      leaf = leaf.lastElementChild;
      // A closed <details> shows only its summary.
      if (leaf instanceof HTMLDetailsElement && !leaf.open) {
        leaf = leaf.querySelector("summary") ?? leaf;
        break;
      }
    }
    host.scrollTop = host.scrollHeight;
    const b = leaf.getBoundingClientRect();
    const h = host.getBoundingClientRect();
    return { ok: b.bottom <= h.bottom + 0.5 && b.top >= h.top - 0.5, leaf: `${leaf.tagName}.${leaf.className}`, b: [b.top, b.bottom], h: [h.top, h.bottom] };
  });
}

for (const size of [{ width: 1280, height: 800 }, { width: 1024, height: 640 }] as const) {
  test(`a Tour line lit: the legend's last row is reachable, ${size.width}x${size.height}`, async ({ page, open }, info) => {
    await page.setViewportSize(size);
    await open("briefing");
    await page.getByRole("button", { name: /Show me around/ }).click();
    const card = page.getByTestId("tour-card");
    await card.getByRole("button", { name: "Next" }).click();
    await expect(page.getByTestId("legend-highlight")).toContainText("Tour: The front door.");
    const r = await endReachable(page, '[data-region="map-corner"]');
    expect(r.ok, JSON.stringify(r)).toBe(true);
    await page.screenshot({ path: info.outputPath(`tour-lit-${size.width}x${size.height}.png`) });
  });

  test(`Path between lit: legend and the Tools panel's last element are reachable, ${size.width}x${size.height}`, async ({ page, open }, info) => {
    await page.setViewportSize(size);
    await open("links-many");
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Path between" }).check();
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000002"); })()`);
    await panel.getByRole("button", { name: "Use selection for From" }).click();
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
    await panel.getByRole("button", { name: "Use selection for To" }).click();
    await expect(page.getByTestId("legend-highlight")).toContainText("Path:");
    const r = await endReachable(page, '[data-region="map-corner"]');
    expect(r.ok, JSON.stringify(r)).toBe(true);
    const p = await endReachable(page, '[data-region="tool-panel"]');
    expect(p.ok, JSON.stringify(p)).toBe(true);
    await page.screenshot({ path: info.outputPath(`path-lit-${size.width}x${size.height}.png`) });
  });
}
