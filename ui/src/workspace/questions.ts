import type { blocks } from "../strings/blocks";

// The rail and suggestion buttons dispatch these identifiers directly.
// Only typed input depends on the English command grammar below.
export type Suggestion = keyof typeof blocks.suggestions;
type Search = { action: "search"; term: string };
type FileAction = "explain" | "dependants" | "imports" | "impact" | "history";
export type FileQuestion = { action: FileAction; target?: string };
export type IndexQuestion =
  | { action: Exclude<Suggestion, FileAction | "stack" | "diff" | "note"> }
  | FileQuestion
  | Search;
export type Question = IndexQuestion | { action: "stack" } | { action: "diff" } | { action: "note" };

const targeted: [FileAction, RegExp][] = [
  ["dependants", /^(?:what|who|which files?) (?:depend(?:s)? on|imports?|calls?|uses?) (.+)$/i],
  ["imports", /^(?:what does|which files? does) (.+?) (?:depend on|import|call|use)$/i],
  ["imports", /^(?:(?:show(?: me)?|what are) )?(?:the )?(?:imports|dependencies|connections) (?:of|for|from) (.+)$/i],
  ["explain", /^explain (.+)$/i],
  ["explain", /^what does (.+?) do$/i],
  ["history", /^(?:show )?history (?:of|for) (.+)$/i],
  ["impact", /^what if (.+?) fails?$/i],
];

function clean(term: string) {
  return term.trim().replace(/^[`"'](.+)[`"']$/, "$1").replaceAll("\\", "/").replace(/^\.\//, "");
}

export function looksLikePath(term: string) {
  return term.includes("/") || /(?:^|\S)\.[\w-]+$/.test(term);
}

export function parseQuestion(input: string): Question {
  const q = input.trim();
  const phrase = q.replace(/\?$/, "");
  // An explicit path can itself include a command word (e.g. history.ts).
  const search = phrase.match(/^(?:find|where is|where does|show me|search for)\s+(.+?)(?: happen)?$/i);
  const term = clean(search?.[1] ?? phrase);
  if (search && !/^show me\s+/i.test(phrase)) return { action: "search", term };
  if (!/\s/.test(term) && looksLikePath(term)) return { action: "search", term };
  for (const [action, pattern] of targeted) {
    const match = phrase.match(pattern);
    if (!match) continue;
    const target = clean(match[1]);
    return /^(?:this|it|this file|the selected file)$/i.test(target) ? { action } : { action, target };
  }
  // An unrecognised question naming a file must never use the current
  // selection as the target of a broad keyword command.
  if (phrase.split(/\s+/).some((word) => looksLikePath(clean(word.replace(/[.,;:!]$/, "")))))
    return { action: "search", term };
  if (/^trace a stack\??$/i.test(q)) return { action: "stack" };
  if (/^review a diff\??$/i.test(q)) return { action: "diff" };
  if (/^write this down\??$/i.test(q)) return { action: "note" };
  if (/verify|limitations|can't answer/i.test(q)) return { action: "limits" };
  if (/largest|biggest|most lines/i.test(q)) return { action: "largest" };
  if (/where should i start|teach me|show me around/i.test(q)) return { action: "tour" };
  if (/what if/i.test(q)) return { action: "impact" };
  if (/impact|depends on|calls this|uses this|blast radius|breaks/i.test(q)) return { action: "dependants" };
  if (/dependencies|imports|connections|calls|uses/i.test(q)) return { action: "imports" };
  if (/history|why is/i.test(q)) return { action: "history" };
  if (/explain|what does/i.test(q)) return { action: "explain" };
  return { action: "search", term };
}

export function needsLinks(q: IndexQuestion) {
  return ["dependants", "impact", "imports", "tour", "start"].includes(q.action);
}
