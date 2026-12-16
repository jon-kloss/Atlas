// A button that asks a question of the selection (the tour's "What depends
// on this") opens Tools with that tool already picked: the click is the
// pick (#542). The panel reads it once when it mounts. Without one, Tools
// opens and waits.

export type StartTool = "blast" | "path" | "cycles" | "unused";

let next: StartTool | null = null;

/** The tool the next Tools panel opens with. */
export function startToolsWith(tool: StartTool): void {
  next = tool;
}

/** Takes the requested tool, once. */
export function takeStartTool(): StartTool | null {
  const tool = next;
  next = null;
  return tool;
}
