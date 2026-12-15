// The command table of the search box (SDD 10: "A command name: lenses,
// tours, tools and settings"). Pure apart from what `run` calls, so Node can
// test the table and the matching.
//
// Each source turns the current state into commands. Later stories add one
// line to `SOURCES`:
// - the lens table (#444) adds its lenses through `lensCommands`, which reads
//   whatever `list_lenses` answers, so new lenses appear with no change here;
// - the tools panel (#449) adds its tools (blast radius, path, cycles,
//   unused: QUESTIONS 50) as a source;
// - "Use a SCIP index" (#457) adds its command as a source.

import type { CustomLensLoaded, LensInfo, MapMode, ScipStatus, Theme } from "../api/bindings.ts";
import type { ToolId } from "../state/store.ts";
import { search as text, tools as toolText } from "../strings.ts";

/** What a command may do. The box passes the real API and store. */
export interface CommandContext {
  mode: MapMode;
  theme: Theme;
  lenses: readonly LensInfo[];
  setMode(mode: MapMode): Promise<void>;
  setTheme(theme: Theme): Promise<void>;
  setLens(lens: LensInfo["id"]): Promise<void>;
  /** Loads a CSV or JSON lens file as the Custom lens (#561). */
  loadCustomLens(path: string): Promise<CustomLensLoaded>;
  fitAll(): Promise<void>;
  /** Opens a tool's panel beside the rail. */
  openTool(tool: ToolId): void;
  /** What is typed in the box, for commands that take an argument (#457). */
  query?: string;
  /** Puts text in the box (a command that wants an argument). */
  setQuery?(query: string): void;
  /** The SCIP index in use, if any (#457). */
  scip?: ScipStatus | null;
  /** Uses a SCIP index file, or forgets it with `null` (#457). */
  useScipIndex?(path: string | null): Promise<void>;
}

export interface Command {
  /** Stable id, also the React key. */
  id: string;
  /** What the row shows and what the query is matched against. */
  name: string;
  /** Other words that find it ("dark" finds the Night theme). */
  keywords?: readonly string[];
  /** Matches whatever is typed (a command made from the query itself). */
  exact?: boolean;
  /**
   * Runs with the box still open: it closes when the command succeeds, and
   * stays open with the message when it fails (a command whose failure the
   * user must read, such as a bad lens file).
   */
  inline?: boolean;
  /** Runs with the box left open: it puts text in the box (#457). */
  keepOpen?: boolean;
  run(ctx: CommandContext): Promise<void> | void;
}

/** A typed full path: `/…`, `~/…`, `C:\…` or `C:/…`, optionally quoted. */
export function looksLikePath(query: string): boolean {
  return /^"?(\/|~\/|[A-Za-z]:[\\/]|\\\\)/.test(query.trim());
}

export type CommandSource = (ctx: CommandContext) => Command[];

/** The map: 2D and 3D, fit everything. */
const mapCommands: CommandSource = (ctx) => [
  ctx.mode === "3d"
    ? { id: "mode-2d", name: text.cmd.mode2d, keywords: ["flat", "top", "2"], run: (c) => c.setMode("2d") }
    : { id: "mode-3d", name: text.cmd.mode3d, keywords: ["perspective", "3"], run: (c) => c.setMode("3d") },
  { id: "fit-all", name: text.cmd.fitAll, keywords: ["home", "overview", "whole", "zoom out"], run: (c) => c.fitAll() },
];

/** Settings: the two themes (SDD 17.5 has the rest; M6). */
const themeCommands: CommandSource = (ctx) =>
  (
    [
      { theme: "night", name: text.cmd.themeNight, keywords: ["dark", "theme"] },
      { theme: "blueprint", name: text.cmd.themeBlueprint, keywords: ["light", "theme"] },
    ] as const
  )
    .filter((t) => t.theme !== ctx.theme)
    .map((t) => ({ id: `theme-${t.theme}`, name: t.name, keywords: t.keywords, run: (c: CommandContext) => c.setTheme(t.theme) }));

/** One command per lens `list_lenses` answers, and the Lenses panel. */
export const lensCommands: CommandSource = (ctx) => [
  ...ctx.lenses.map((lens) => ({
    id: `lens-${lens.id}`,
    name: text.cmd.lens(lens.name),
    keywords: ["lens", "colour", "color", "height"],
    run: (c: CommandContext) => c.setLens(lens.id),
  })),
  { id: "tool-lenses", name: text.cmd.openLenses, keywords: ["lens", "panel", "tool"], run: (c) => c.openTool("lenses") },
];

/**
 * The Custom lens file (#561, SDD 9): the path is typed or pasted into the
 * box; with a path typed the command names it, otherwise it says what to do.
 */
export const customLensCommands: CommandSource = (ctx) => {
  const path = (ctx.query ?? "").trim();
  // A path that ends in .scip is for the SCIP index command (#457).
  if (looksLikePath(path) && scipPath(path) === null) {
    return [
      {
        id: "custom-lens-load",
        name: text.cmd.customLensPath(path),
        exact: true,
        inline: true,
        run: async (c) => {
          await c.loadCustomLens(path);
        },
      },
    ];
  }
  return [
    {
      id: "custom-lens-load",
      name: text.cmd.customLens,
      keywords: ["custom", "lens", "csv", "json", "load", "values"],
      inline: true,
      run: () => {
        throw new Error(text.cmd.customLensNeedsPath);
      },
    },
  ];
};

/** The tools panel (#449; QUESTIONS 50: each tool is also a command). */
const toolCommands: CommandSource = () => [
  {
    id: "tool-tools",
    name: toolText.searchCommand,
    keywords: ["blast", "radius", "depends", "impact", "tool", "panel"],
    run: (c) => c.openTool("tools"),
  },
];

/**
 * The path a query names for a SCIP index (#457): `scip <path>`, or a path
 * that ends in `.scip`; `null` otherwise.
 */
export function scipPath(query: string | undefined): string | null {
  const q = (query ?? "").trim();
  if (/^scip\s+\S/i.test(q)) return q.replace(/^scip\s+/i, "").trim();
  if (/\.scip$/i.test(q)) return q;
  return null;
}

/**
 * A SCIP index (#457, SDD 18.3): with a path typed, use it; without, put
 * `scip ` in the box so the path can follow; with one in use, stop using it.
 */
export const scipCommands: CommandSource = (ctx) => {
  if (ctx.useScipIndex == null) return [];
  const keywords = ["scip", "exact", "index", "connections", "lsif"];
  const path = scipPath(ctx.query);
  const out: Command[] = [];
  if (path != null) {
    out.push({
      id: "scip-use",
      name: text.cmd.scipUse(path),
      keywords: [...keywords, path.toLowerCase(), (ctx.query ?? "").trim().toLowerCase()],
      run: (c) => c.useScipIndex?.(path),
    });
  } else {
    out.push({
      id: "scip-ask",
      name: text.cmd.scipAsk,
      keywords,
      keepOpen: true,
      run: (c) => c.setQuery?.("scip "),
    });
  }
  if (ctx.scip != null) {
    out.push({
      id: "scip-forget",
      name: text.cmd.scipForget(ctx.scip.file),
      keywords,
      run: (c) => c.useScipIndex?.(null),
    });
  }
  return out;
};

/** Every source of commands. Later stories add their line here. */
export const SOURCES: CommandSource[] = [
  mapCommands,
  lensCommands,
  customLensCommands,
  themeCommands,
  toolCommands,
  scipCommands,
];

export function allCommands(ctx: CommandContext, sources: readonly CommandSource[] = SOURCES): Command[] {
  return sources.flatMap((s) => s(ctx));
}

/**
 * How well `query` names `cmd`: 3 the name starts with it, 2 a word of the
 * name or a keyword starts with it, 1 its letters appear in order in the
 * name, 0 no match. Case folded.
 */
export function commandScore(query: string, cmd: Command): number {
  const q = query.trim().toLowerCase();
  if (q === "") return 0;
  if (cmd.exact) return 4;
  const name = cmd.name.toLowerCase();
  if (name.startsWith(q)) return 3;
  const words = [...name.split(/[\s:]+/), ...(cmd.keywords ?? []).map((k) => k.toLowerCase())];
  if (words.some((w) => w.startsWith(q))) return 2;
  // Letters in order: only for queries of three or more, so "a" does not
  // list every command.
  if (q.length >= 3) {
    let j = 0;
    for (let i = 0; i < name.length && j < q.length; i++) if (name[i] === q[j]) j++;
    if (j === q.length) return 1;
  }
  return 0;
}

/** The commands `query` matches, best first, then by name. */
export function matchCommands(query: string, commands: readonly Command[]): Command[] {
  return commands
    .map((cmd) => ({ cmd, score: commandScore(query, cmd) }))
    .filter((c) => c.score > 0)
    .sort((a, b) => b.score - a.score || a.cmd.name.localeCompare(b.cmd.name))
    .map((c) => c.cmd);
}
