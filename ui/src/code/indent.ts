// The indentation of a file (#144): tabs, or the most common step of leading
// spaces between neighbouring lines (2, 4 or 8). Pure: no DOM, no CodeMirror.

export interface Indent {
  /** What one level of indentation inserts. */
  unit: string;
  /** Columns a tab character takes. */
  tabSize: number;
}

/** What a file with no indented lines gets. */
export const DEFAULT_INDENT: Indent = { unit: "    ", tabSize: 4 };

const STEPS = [2, 4, 8] as const;
/** Lines looked at: enough to decide, cheap on a 100,000-line file. */
const MAX_LINES = 10_000;

/** The indentation `text` uses. */
export function detectIndent(text: string): Indent {
  let tabs = 0;
  let spaced = 0;
  const steps = new Map<number, number>();
  let prev = 0;
  let seen = 0;
  let at = 0;
  while (at <= text.length && seen < MAX_LINES) {
    let end = text.indexOf("\n", at);
    if (end < 0) end = text.length;
    seen++;
    let i = at;
    while (i < end && text[i] === " ") i++;
    const spaces = i - at;
    const first = text[i];
    const blank = i >= end || first === "\r";
    if (!blank) {
      if (spaces === 0 && first === "\t") {
        tabs++;
      } else {
        if (spaces > 0) spaced++;
        const d = Math.abs(spaces - prev);
        if (d > 0) steps.set(d, (steps.get(d) ?? 0) + 1);
        prev = spaces;
      }
    }
    at = end + 1;
  }
  if (tabs > spaced) return { unit: "\t", tabSize: 4 };
  let best: number | null = null;
  let bestCount = 0;
  for (const step of STEPS) {
    const n = steps.get(step) ?? 0;
    // Ties go to the smaller step: a 4-space file also steps by 8 now and then.
    if (n > bestCount) {
      best = step;
      bestCount = n;
    }
  }
  if (best == null) return DEFAULT_INDENT;
  return { unit: " ".repeat(best), tabSize: best };
}
