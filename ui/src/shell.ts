// What the native shell (crates/atlas-app) tells the page: which layout is
// active, which region this webview shows, why, and whether the compositing
// self-test is running. The shell sets `window.__ATLAS_SHELL__` in an
// initialization script before the page runs and later merges updates into
// it and dispatches a `atlas-shell` event (see crates/atlas-app/src/webui.rs).
// No IPC permission is needed for either direction.
//
// Kept free of React and of non-erasable TypeScript syntax so Node's test
// runner can load it directly (ui/test/shell.test.mjs).

export type Layout = "overlay" | "docked";

// "full": the one transparent webview over the whole window (overlay).
// "top", "rail" and "inspector": the three opaque webviews around the map
// (docked, #128): the top bar, the left column and the right column.
export type Region = "full" | "top" | "rail" | "inspector";

export type ReasonKind =
  | "pending"
  | "self-test-passed"
  | "self-test-failed"
  | "forced"
  | "assumed";

export type ThemeName = "night" | "blueprint";

export interface ShellConfig {
  layout: Layout;
  region: Region;
  // The self-test is running: show only the test patch on a transparent page.
  selfTest: boolean;
  // Make the page opaque (`--debug-opaque-page`) so the self-test fails.
  opaquePage: boolean;
  // `atlas-app --bench shell-frame`: animate one panel continuously, to test
  // that interface work cannot slow the map (SDD 18.8, #14).
  benchBusy: boolean;
  // `--overlay-check` and `--bench shell-frame`: show the M0 sample panels
  // instead of the window layout's regions (#127).
  samplePanels: boolean;
  // The theme the shell starts with (`--theme`, `ATLAS_THEME`), so the first
  // paint has it. Later changes arrive as `themeChanged` events.
  theme: ThemeName;
  // Map test override. Null follows the OS media query.
  motionOverride: boolean | null;
  reason: ReasonKind;
  detail: string;
  // Show the one-time "transparent layer not available" notice (SDD 17.3).
  notice: boolean;
}

export const SHELL_EVENT = "atlas-shell";

// Used when the page runs without the shell (a plain browser, the Vite dev
// page): overlay layout, everything in one page, no test.
export const DEFAULT_CONFIG: ShellConfig = {
  layout: "overlay",
  region: "full",
  selfTest: false,
  opaquePage: false,
  benchBusy: false,
  samplePanels: false,
  theme: "night",
  motionOverride: null,
  reason: "pending",
  detail: "",
  notice: false,
};

const LAYOUTS: readonly string[] = ["overlay", "docked"];
const THEME_NAMES: readonly string[] = ["night", "blueprint"];
const REGIONS: readonly string[] = ["full", "top", "rail", "inspector"];
const REASONS: readonly string[] = [
  "pending",
  "self-test-passed",
  "self-test-failed",
  "forced",
  "assumed",
];

function pick<T extends string>(value: unknown, allowed: readonly string[], fallback: T): T {
  return typeof value === "string" && allowed.includes(value) ? (value as T) : fallback;
}

function flag(value: unknown, fallback: boolean): boolean {
  return typeof value === "boolean" ? value : fallback;
}

// Reads whatever the shell put on `window.__ATLAS_SHELL__`. Anything missing
// or malformed falls back to the default, so a bad value can never break the
// page. A docked layout never uses the "full" region and an overlay layout
// only uses it.
export function parseShellConfig(raw: unknown): ShellConfig {
  if (typeof raw !== "object" || raw === null) {
    return { ...DEFAULT_CONFIG };
  }
  const r = raw as Record<string, unknown>;
  const layout = pick<Layout>(r.layout, LAYOUTS, DEFAULT_CONFIG.layout);
  let region = pick<Region>(r.region, REGIONS, DEFAULT_CONFIG.region);
  if (layout === "overlay") {
    region = "full";
  } else if (region === "full") {
    region = "inspector";
  }
  const selfTest = layout === "overlay" && flag(r.selfTest, false);
  return {
    layout,
    region,
    selfTest,
    opaquePage: flag(r.opaquePage, false),
    benchBusy: !selfTest && layout === "overlay" && flag(r.benchBusy, false),
    samplePanels: !selfTest && layout === "overlay" && flag(r.samplePanels, false),
    theme: pick<ThemeName>(r.theme, THEME_NAMES, DEFAULT_CONFIG.theme),
    motionOverride: typeof r.motionOverride === "boolean" ? r.motionOverride : null,
    reason: pick<ReasonKind>(r.reason, REASONS, DEFAULT_CONFIG.reason),
    detail: typeof r.detail === "string" ? r.detail : "",
    notice: !selfTest && layout === "docked" && flag(r.notice, false),
  };
}

// The class names the root element carries for a configuration.
export function rootClasses(config: ShellConfig): string[] {
  const classes = [`layout-${config.layout}`, `region-${config.region}`];
  if (config.selfTest) classes.push("selftest");
  if (config.opaquePage) classes.push("opaque-page");
  if (config.benchBusy) classes.push("bench-busy");
  return classes;
}

// A one-line description of why this layout is active, for the notice.
export function reasonText(config: ShellConfig): string {
  const base: Record<ReasonKind, string> = {
    pending: "Layout not decided yet.",
    "self-test-passed": "The compositing self-test passed.",
    "self-test-failed": "The compositing self-test failed.",
    forced: "The layout was set by hand.",
    assumed: "Chosen from platform facts; compositing was not measured.",
  };
  if (!config.detail) return base[config.reason];
  const detail = config.detail[0].toUpperCase() + config.detail.slice(1);
  return `${base[config.reason]} ${detail}${/[.!?]$/.test(detail) ? "" : "."}`;
}

// Whether the page runs inside the Tauri shell. The one place that decides
// it: the API client uses it to refuse the mock backend inside the shell.
export function inShell(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}
