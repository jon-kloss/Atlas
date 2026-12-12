import { expect, test } from "./fixtures";

test("the page loads against the mock backend and shows the probe", async ({ page, open, shot }) => {
  await open();
  await expect(page).toHaveTitle("Atlas");
  await expect(page.getByTestId("api-probe")).toHaveText("seq 7, lens size, repository small");
  await shot("small");
  // A stable view, compared with the reference drawn by the CI image. Other
  // machines, a cloud container included, draw text edges differently (about
  // 4,000 pixels), so the comparison runs in CI only; the shot above is kept.
  if (process.env.CI) await expect(page).toHaveScreenshot("small.png");
});

test("the content security policy of the shell is in force", async ({ page, open, problems }) => {
  const response = await page.goto("/?mock=small");
  const csp = response?.headers()["content-security-policy"] ?? "";
  expect(csp).toContain("default-src 'self'");
  expect(csp).toContain("object-src 'none'");
  await open();
  // An inline script is refused under the policy: the violation is an error
  // event, listened for here so it does not count as a problem.
  const blocked = await page.evaluate(
    () =>
      new Promise<boolean>((resolve) => {
        document.addEventListener("securitypolicyviolation", () => resolve(true), { once: true });
        const s = document.createElement("script");
        s.textContent = "window.__ran = true";
        document.head.append(s);
        setTimeout(() => resolve(false), 1000);
      }),
  );
  expect(blocked).toBe(true);
  // The refusal is also logged as an error: that one is expected here.
  expect(problems.list.filter((p) => p.includes("Content Security Policy"))).toHaveLength(1);
  problems.list.length = 0;
  expect(await page.evaluate(() => (window as unknown as { __ran?: boolean }).__ran)).toBeUndefined();
});
