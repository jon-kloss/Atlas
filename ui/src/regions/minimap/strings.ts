// The minimap's visible and spoken text (#134). Kept beside the component:
// repository text never goes in here, and nothing is drawn onto the canvas
// from a district name.

export const MINIMAP = {
  label: "Minimap: the whole city from above. The frame is the current view.",
  hint: "Arrow keys move the view. Shift makes the step larger.",
  empty: "No city to show yet",
  resetRotation: "Reset rotation",
} as const;
