import type { blocks } from "../strings/blocks";

// The rail and suggestion buttons dispatch these identifiers directly.
// Only typed input depends on the English command grammar below.
export type Suggestion = keyof typeof blocks.suggestions;
type Search = { action: "search"; term: string };
export type Question = { action: Suggestion } | Search;
export type IndexQuestion = { action: Exclude<Suggestion, "stack" | "diff" | "note"> } | Search;

export function parseQuestion(input: string): Question {
  const q = input.trim();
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
  const term = q.replace(/^(find|where is|where does|show me|search for)\s+/i, "").replace(/( happen)?\?$/, "");
  return { action: "search", term };
}

export function needsLinks(q: IndexQuestion) {
  return ["dependants", "impact", "imports", "tour", "start"].includes(q.action);
}
