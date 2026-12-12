// Design tokens, themes and bundled fonts (#126).
import { expect, test } from "./fixtures";

const ground = () => getComputedStyle(document.documentElement).getPropertyValue("--ground").trim();

test("the page starts in Night and loads the bundled Plex files from its own origin", async ({
  baseURL,
  page,
  open,
  shot,
}) => {
  const fonts: string[] = [];
  const remote: string[] = [];
  page.on("request", (r) => {
    const u = new URL(r.url());
    if (u.protocol.startsWith("http") && u.origin !== new URL(String(baseURL)).origin) remote.push(r.url());
    if (/\.woff2?$/.test(u.pathname)) fonts.push(u.pathname);
  });
  await open("small");
  expect(await page.evaluate(() => document.documentElement.dataset.theme)).toBe("night");
  expect((await page.evaluate(ground)).toUpperCase()).toBe("#070B18");
  const loaded = await page.evaluate(() => ({
    sans: document.fonts.check('14px "IBM Plex Sans"'),
    mono: document.fonts.check('14px "IBM Plex Mono"'),
    families: [...document.fonts].filter((f) => f.status === "loaded").map((f) => f.family.replaceAll('"', "")),
  }));
  expect(loaded.sans && loaded.mono).toBe(true);
  expect(loaded.families).toContain("IBM Plex Sans");
  expect(fonts.length).toBeGreaterThan(0);
  expect(fonts.every((f) => f.includes("/assets/") && f.includes("ibm-plex"))).toBe(true);
  expect(remote).toEqual([]);
  // The text really is Plex: the heading's used font, not a system face.
  const used = await page.evaluate(() => getComputedStyle(document.body).fontFamily);
  expect(used).toMatch(/^"?IBM Plex Sans"?, sans-serif$/);
  await shot("night");
});

test("--theme blueprint reaches the first paint, and set_theme switches at run time", async ({
  page,
  open,
  shot,
}) => {
  // What the shell's initialization script does for `--theme blueprint`.
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "overlay",
      region: "full",
      theme: "blueprint",
    };
  });
  // The boot script (public/theme-boot.js) sets the theme in <head>, before
  // the page's own module script runs.
  const early: string[] = [];
  await page.exposeFunction("__early", (t: string) => early.push(t));
  await page.addInitScript(() => {
    // The document exists before <html> does: watch it and everything below.
    new MutationObserver((_, o) => {
      const t = document.documentElement?.dataset.theme;
      if (t) {
        (window as unknown as { __early: (t: string) => void }).__early(t);
        o.disconnect();
      }
    }).observe(document, { attributes: true, attributeFilter: ["data-theme"], subtree: true });
  });
  await open("small");
  expect(early[0]).toBe("blueprint");
  expect(await page.evaluate(() => document.documentElement.dataset.theme)).toBe("blueprint");
  expect((await page.evaluate(ground)).toUpperCase()).toBe("#F4F1EA");
  await shot("blueprint");

  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setTheme("night"); })()`);
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.theme)).toBe("night");
  expect((await page.evaluate(ground)).toUpperCase()).toBe("#070B18");
});

test("the translucent panel is the panel colour at the theme's opacity, and the page stays transparent", async ({
  page,
  open,
}) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "blueprint", samplePanels: true };
  });
  await open("small");
  const bg = await page.evaluate(() => ({
    panel: getComputedStyle(document.querySelector(".panel-translucent")!).backgroundColor,
    body: getComputedStyle(document.body).backgroundColor,
    html: getComputedStyle(document.documentElement).backgroundColor,
  }));
  // Blueprint: #FFFFFF at 92%.
  expect(bg.panel).toMatch(/^color\(srgb 1 1 1 \/ 0\.92\)$|^rgba\(255, 255, 255, 0\.92\)$/);
  expect(bg.body).toBe("rgba(0, 0, 0, 0)");
  expect(bg.html).toBe("rgba(0, 0, 0, 0)");
});
