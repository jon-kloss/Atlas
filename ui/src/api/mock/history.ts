// Mock answers for the History tab (#503), made up from a scenario's files
// the same way every time. Authors are invented, never real people:
// "Author A", "Author B" and "Author C". The real command is
// crates/atlas-app/src/repo/history.rs; the rules here match it:
//
// - file i has 6 + 7·(i mod 9) commits, first on 14 November 2023 and last
//   a fixed number of days later; Author A wrote about 60% of its lines,
//   Author B 30%, Author C the rest (the fifth file, and every fifth after it,
//   is all Author A's);
// - while blame is still being read, authors are counted by commits;
// - a file changes with the next file and the one after, with shares of
//   55% and 30%;
// - a module, unit or region sums its files and lists the 5 changed most;
// - a symbol answers for the first file.

import type { HistoryAuthor, HistoryFile, HistoryInfo, HistoryPhase, NodeId, NodeRef } from "../bindings.ts";
import { ApiFailure } from "../backend.ts";

const FIRST = 1_700_000_000;
const DAY = 86_400;
const AUTHORS = ["Author A", "Author B", "Author C"] as const;

const commitsOf = (i: number) => 6 + 7 * (i % 9);

function authorsOf(i: number, commits: number, lines: number, byLines: boolean): HistoryAuthor[] {
  const shares = i % 5 === 4 ? [1, 0, 0] : [0.6, 0.3, 0.1];
  return AUTHORS.map((name, k) => ({
    name,
    commits: Math.round(commits * shares[k]),
    lines: byLines ? Math.round(lines * shares[k]) : 0,
    share: shares[k],
  })).filter((a) => a.share > 0);
}

/** The History tab's mock over `nodes()`; `hasRepo()` false answers `noRepository`. */
export function createMockHistory(
  nodes: () => NodeRef[],
  hasRepo: () => boolean,
  phase: () => HistoryPhase,
): { getHistory(node: NodeId): Promise<HistoryInfo> } {
  const fileRow = (n: NodeRef, commits: number, share: number): HistoryFile => ({
    id: n.id,
    name: n.name,
    path: n.path ?? "",
    commits,
    share,
  });
  return {
    async getHistory(id) {
      if (!hasRepo()) throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      const all = nodes();
      const files = all.filter((n) => n.kind === "file");
      const node = all.find((n) => n.id === id);
      if (!node) throw new ApiFailure({ code: "notFound", message: `mock: no node ${id}` });
      const byLines = phase() === "ready";
      const lastOf = (i: number) => FIRST + (40 + 13 * (i % 7)) * DAY;
      if (node.kind === "file" || node.kind === "symbol") {
        const i = node.kind === "file" ? files.indexOf(node) : 0;
        const commits = commitsOf(i);
        const next = [1, 2].map((d) => files[(i + d) % files.length]).filter((f, k, a) => f !== node && a.indexOf(f) === k);
        const together = next.map((f, k) => fileRow(f, Math.max(1, Math.round(commits * [0.55, 0.3][k])), [0.55, 0.3][k]));
        const authors = authorsOf(i, commits, 40 * commits, byLines);
        return {
          node: id,
          scope: "file",
          ofFile: node.kind === "symbol" && files[0] ? files[0].id : null,
          commits,
          files: 1,
          firstCommit: FIRST,
          lastChange: lastOf(i),
          authorsTotal: authors.length,
          basis: byLines ? "lines" : "commits",
          authors,
          together,
          togetherTotal: together.length,
          busiest: [],
        };
      }
      if (node.kind !== "module" && node.kind !== "unit" && node.kind !== "region") {
        throw new ApiFailure({ code: "notFound", message: `mock: no history for ${id}` });
      }
      const per = files.map((f, i) => ({ f, i, c: commitsOf(i) }));
      const total = per.reduce((s, p) => s + p.c, 0);
      const part = (p: { i: number; c: number }, name: string) => {
        const a = authorsOf(p.i, p.c, 40 * p.c, byLines).find((x) => x.name === name);
        return a ? (byLines ? a.lines : a.commits) : 0;
      };
      const mix = AUTHORS.map((name) => per.reduce((s, p) => s + part(p, name), 0));
      const whole = mix.reduce((a, b) => a + b, 0);
      const authors: HistoryAuthor[] = AUTHORS.map((name, k) => ({
        name,
        commits: Math.round(total * (mix[k] / Math.max(1, whole))),
        lines: byLines ? mix[k] : 0,
        share: mix[k] / Math.max(1, whole),
      })).filter((a) => a.share > 0);
      const busiest = [...per]
        .sort((a, b) => b.c - a.c || (a.f.path ?? "").localeCompare(b.f.path ?? ""))
        .slice(0, 5)
        .map((p) => fileRow(p.f, p.c, p.c / Math.max(1, total)));
      return {
        node: id,
        scope: "container",
        ofFile: null,
        commits: total,
        files: files.length,
        firstCommit: files.length ? FIRST : null,
        lastChange: files.length ? Math.max(...per.map((p) => lastOf(p.i))) : null,
        authorsTotal: authors.length,
        basis: byLines ? "lines" : "commits",
        authors,
        together: [],
        togetherTotal: 0,
        busiest,
      };
    },
  };
}
