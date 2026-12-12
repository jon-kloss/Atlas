import { afterEach, beforeEach, expect, test } from "vitest";
import { act, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { App } from "./App";
import { createApi } from "./api/client";
import { createMockBackend } from "./api/mock/index";
import { atlasStore, connect } from "./state/store";
import { applyTheme } from "./theme";

const tokensCss = readFileSync(resolve(process.cwd(), "src/styles/tokens.css"), "utf8");
const bootScript = readFileSync(resolve(process.cwd(), "public/theme-boot.js"), "utf8");
const root = document.documentElement;
const ground = () => getComputedStyle(root).getPropertyValue("--ground").trim().toUpperCase();

beforeEach(() => {
  const style = document.createElement("style");
  style.id = "tokens";
  style.textContent = tokensCss;
  document.head.append(style);
});

afterEach(() => {
  document.getElementById("tokens")?.remove();
  delete root.dataset.theme;
  delete (window as unknown as { __ATLAS_SHELL__?: unknown }).__ATLAS_SHELL__;
});

test("applyTheme switches the computed --ground between the two token sets", () => {
  // No attribute: Night, the default.
  expect(ground()).toBe("#070B18");
  applyTheme("blueprint");
  expect(root.dataset.theme).toBe("blueprint");
  expect(ground()).toBe("#F4F1EA");
  applyTheme("night");
  expect(ground()).toBe("#070B18");
});

function runBoot() {
  // The classic script as the browser runs it (the page's CSP forbids eval,
  // the test has no such policy).
  new Function(bootScript)();
}

test("the boot script puts the shell's theme on <html> and defaults to Night", () => {
  runBoot();
  expect(root.dataset.theme).toBe("night");
  (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "blueprint" };
  runBoot();
  expect(root.dataset.theme).toBe("blueprint");
  (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "sepia" };
  runBoot();
  expect(root.dataset.theme).toBe("night");
});

test("the app follows the shell's theme at start and themeChanged afterwards", async () => {
  (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "blueprint" };
  // The store reads the shell's configuration when it connects.
  const backend = createMockBackend("small", (run) => run());
  const api = createApi(backend);
  await act(async () => {
    await connect(api);
  });
  render(<App />);
  expect(root.dataset.theme).toBe("blueprint");
  expect(ground()).toBe("#F4F1EA");
  await act(async () => {
    await api.setTheme("night");
  });
  expect(root.dataset.theme).toBe("night");
  expect(ground()).toBe("#070B18");
  expect(atlasStore.getState().mirror?.theme).toBe("night");
});
