import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Profiler } from "react";
import { api } from "../../api/client";
import type { Location, NodeRef, RepoInfo, ZoomLevel } from "../../api/bindings";
import { EMPTY_SNAPSHOT } from "../../state/reduce";
import { atlasStore } from "../../state/store";
import { IdentityBar } from "../Regions";

const node = (id: string, kind: NodeRef["kind"], name: string, path: string | null = null): NodeRef => ({
  id: id.padStart(16, "0"),
  kind,
  name,
  path,
});
const UNIT = node("10", "unit", "web", "packages/web");
const MODULE = node("20", "module", "api", "packages/web/src/api");
const FILE = node("1", "file", "client.ts", "packages/web/src/api/client.ts");
const SYMBOL = node("5", "symbol", "connect");

const ALL: ZoomLevel[] = ["systems", "modules", "files", "symbols", "code"];

function show(location: Location, repo: Partial<RepoInfo> | null = {}) {
  const base = { name: "atlas", branch: "main", rootLabel: "~/atlas", levels: ALL, git: "full" as const };
  atlasStore.setState({
    mirror: { ...EMPTY_SNAPSHOT, location, repo: repo === null ? null : { ...base, ...repo } },
  });
}

beforeEach(() => {
  vi.spyOn(api, "flyTo").mockResolvedValue();
  vi.spyOn(api, "jumpToLevel").mockResolvedValue();
  vi.spyOn(api, "fitAll").mockResolvedValue();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  atlasStore.setState({ mirror: null });
});

const full: Location = { level: "symbols", unit: UNIT, module: MODULE, file: FILE, symbol: SYMBOL };

test("the bar names the repository, branch and each segment under the centre", () => {
  show(full);
  render(<IdentityBar />);
  expect(screen.getByRole("button", { name: "Show the whole repository atlas" })).toBeTruthy();
  expect(screen.getByLabelText("Branch main")).toBeTruthy();
  const names = screen.getAllByRole("button").map((b) => b.getAttribute("aria-label"));
  expect(names).toContain("Zoom to unit web");
  expect(names).toContain("Zoom to module src/api");
  expect(names).toContain("Zoom to file client.ts");
  expect(names).toContain("Zoom to symbol connect");
});

test("each segment flies to its node at the level it opens, and the name fits the whole repository", () => {
  show(full);
  render(<IdentityBar />);
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  click("Zoom to unit web");
  click("Zoom to module src/api");
  click("Zoom to file client.ts");
  click("Zoom to symbol connect");
  expect(api.flyTo).toHaveBeenNthCalledWith(1, { node: UNIT.id, level: "modules" });
  expect(api.flyTo).toHaveBeenNthCalledWith(2, { node: MODULE.id, level: "files" });
  expect(api.flyTo).toHaveBeenNthCalledWith(3, { node: FILE.id, level: "symbols" });
  expect(api.flyTo).toHaveBeenNthCalledWith(4, { node: SYMBOL.id, level: "code" });
  click("Show the whole repository atlas");
  expect(api.fitAll).toHaveBeenCalledTimes(1);
});

test("the ladder marks the active level, and a click jumps", () => {
  show({ level: "files", unit: UNIT });
  render(<IdentityBar />);
  const current = document.querySelectorAll('[aria-current="step"]');
  expect(current).toHaveLength(1);
  expect(current[0].getAttribute("aria-label")).toBe("Jump to Files level");
  expect(current[0].classList.contains("is-active")).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Jump to Code level" }));
  expect(api.jumpToLevel).toHaveBeenCalledWith("code");
  act(() => show({ level: "code", unit: UNIT }));
  expect(document.querySelector('[aria-current="step"]')?.getAttribute("aria-label")).toBe("Jump to Code level");
});

test("levels the project skips are disabled", () => {
  show({ level: "files" }, { levels: ["files", "symbols", "code"] });
  render(<IdentityBar />);
  for (const [name, disabled] of [
    [/^Level 1, Systems: not available/, true],
    [/^Level 2, Modules: not available/, true],
    ["Jump to Files level", false],
    ["Jump to Code level", false],
  ] as const) {
    expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(disabled);
  }
  fireEvent.click(screen.getByRole("button", { name: /^Level 1, Systems: not available/ }));
  expect(api.jumpToLevel).not.toHaveBeenCalled();
});

test("every level button has a plain tooltip, and a skipped one says why it is not available (#542)", () => {
  show({ level: "files" }, { levels: ["files", "symbols", "code"] });
  render(<IdentityBar />);
  const rungs = screen.getByRole("list", { name: "Zoom level" }).querySelectorAll("button");
  expect([...rungs].map((b) => b.title)).toEqual([
    "Level 1, Systems: not available. This project is small, so it starts below this level.",
    "Level 2, Modules: not available. This project is small, so it starts below this level.",
    "Level 3, Files: one building for each file",
    "Level 4, Symbols: the functions and types inside a file",
    "Level 5, Code: the source text itself",
  ]);
  for (const b of rungs) expect(b.getAttribute("aria-label")).toBeTruthy();
});

test("missing segments are absent and no branch means no branch badge", () => {
  show({ level: "systems" }, { branch: null });
  render(<IdentityBar />);
  expect(screen.queryByLabelText(/^Branch/)).toBeNull();
  expect(screen.queryByRole("navigation", { name: "Location" })).toBeNull();
});

test("no repository open shows no repository badge", () => {
  show({ level: "systems" }, null);
  render(<IdentityBar />);
  expect(screen.queryByRole("button", { name: /whole repository/ })).toBeNull();
});

test("a file named with HTML is shown as text and creates no element", () => {
  const evil = node("2", "file", "`<img src=x onerror=alert(1)>`.ts", "src/`<img src=x onerror=alert(1)>`.ts");
  show({ level: "symbols", file: evil });
  const { container } = render(<IdentityBar />);
  expect(container.querySelector("img")).toBeNull();
  expect(container.textContent).toContain("<img src=x");
  const button = screen.getByRole("button", { name: /^Zoom to file/ });
  expect(button.querySelector("*:not(bdi)")).toBeNull();
});

test("direction controls stay inside their own <bdi>, between the separators", () => {
  const rtl = node("3", "file", "a‮b‮c.ts");
  show({ level: "symbols", unit: UNIT, file: rtl });
  const { container } = render(<IdentityBar />);
  const bdis = container.querySelectorAll(".identity-crumbs button > bdi");
  expect(bdis).toHaveLength(2);
  expect(bdis[1].textContent).toContain("‮");
  // The separator is outside every <bdi>: nothing a name holds can reach it.
  const sep = container.querySelector(".identity-sep");
  expect(sep?.querySelector("bdi")).toBeNull();
  expect(sep?.textContent).toBe("/");
});

test("a 200-character path is cut in the middle and the last segment is cut least", () => {
  const long = `${"d".repeat(100)}/${"e".repeat(99)}`;
  show({ level: "files", unit: node("10", "unit", "u".repeat(200)), file: node("1", "file", long, long) });
  const { container } = render(<IdentityBar />);
  const bdis = [...container.querySelectorAll(".identity-crumbs button > bdi")].map((b) => Array.from(b.textContent ?? "").length);
  expect(bdis).toEqual([18, 36]);
  // The full text stays reachable in the accessible name.
  expect(screen.getByRole("button", { name: `Zoom to file ${long}` })).toBeTruthy();
});

test("the bar re-renders on a location change and not on camera events", () => {
  show(full);
  let renders = 0;
  render(
    <Profiler id="bar" onRender={() => (renders += 1)}>
      <IdentityBar />
    </Profiler>,
  );
  const before = renders;
  act(() => {
    for (let i = 0; i < 30; i++) {
      atlasStore.setState((s) => ({
        mirror: s.mirror && {
          ...s.mirror,
          camera: { ...s.mirror.camera, heading: i },
        },
      }));
    }
  });
  expect(renders).toBe(before);
  act(() => show({ ...full, level: "code" }));
  expect(renders).toBeGreaterThan(before);
});

test("every button is a tab stop with a name", () => {
  show(full);
  render(<IdentityBar />);
  for (const b of screen.getAllByRole("button") as HTMLButtonElement[]) {
    expect(b.getAttribute("aria-label")).toBeTruthy();
    expect(b.tabIndex).toBe(0);
  }
});

test("a detached HEAD shows the short commit id where the branch goes (#587)", () => {
  show(full, { branch: null, detachedAt: "3a1b2c4" });
  render(<IdentityBar />);
  expect(screen.getByLabelText("detached at 3a1b2c4")).toBeTruthy();
  expect(screen.queryByLabelText(/^Branch /)).toBeNull();
});

test("no chip with no branch and no commit id (no Git)", () => {
  show(full, { branch: null, detachedAt: null });
  render(<IdentityBar />);
  expect(screen.queryByLabelText(/^Branch /)).toBeNull();
  expect(screen.queryByLabelText(/^detached at/)).toBeNull();
});
