// Sizes of the docked arrangement (#128, SDD 18.8). Pure, so Node's test
// runner covers it. Rust keeps the same numbers (crates/atlas-app/src/
// layout.rs) and is the authority: it clamps whatever the page asks for and
// gives way when the window is too narrow.

/** The rail alone (`RAIL_WIDTH`). */
export const RAIL_WIDTH = 72;
/** The tool panel beside the rail in the left column. */
export const TOOL_PANEL_WIDTH = 280;
/** The inspector column when the app starts (SDD 17.1). */
export const INSPECTOR_WIDTH = 420;
/**
 * The window width the inspector frame computes its maximum from. The
 * docked inspector cannot see the window, so it takes Rust's maximum
 * (`MAX_RIGHT_WIDTH`, 1600) as half of this; Rust keeps the map visible.
 */
export const DOCKED_SPAN = 3200;

/** The left column's width for a tool panel open or not. */
export function leftWidth(toolOpen: boolean): number {
  return toolOpen ? RAIL_WIDTH + TOOL_PANEL_WIDTH : RAIL_WIDTH;
}

/**
 * The width the expand button brings the inspector back to: the last width
 * it had open, else the default.
 */
export function expandWidth(lastOpen: number | null): number {
  return lastOpen != null && Number.isFinite(lastOpen) && lastOpen > 0 ? lastOpen : INSPECTOR_WIDTH;
}

/**
 * Whether a close request must open the collapsed inspector first: the code
 * panel's unsaved-edits prompt lives in the inspector's webview, which is
 * too narrow to see while collapsed. Only a new request counts.
 */
export function expandForClose(previous: number, request: number, right: number): boolean {
  return request > previous && right === 0;
}
