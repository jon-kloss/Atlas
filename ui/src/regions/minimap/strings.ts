// The minimap's visible and spoken text (#134). Kept beside the component:
// repository text never goes in here, and nothing is drawn onto the canvas
// from a district name.

export const MINIMAP = {
  label: "Minimap: the whole city from above, north up. The frame is the current view.",
  hint: "Arrow keys move the view. Shift makes the step larger.",
  empty: "No city to show yet",
  resetRotation: "Reset rotation",
  north: "N",
} as const;

/** The compass's tooltip: what the click does and where it points now. */
export function compassTitle(degrees: number): string {
  return degrees === 0 ? "Facing north" : `Facing ${degrees}° from north. Click to face north.`;
}
