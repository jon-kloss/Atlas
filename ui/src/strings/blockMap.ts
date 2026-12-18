export const blockMap = {
  legend: "Map legend",
  incoming: "Used by",
  outgoing: "Uses",
  limited: (limit: number) =>
    `Showing up to ${limit} ribbons. Wider bundles combine links by folder or repository. Open Connections for the full list.`,
  confidence: "Arrows show direction. Exact and resolved links are solid, likely links are thinner, and possible links are dashed.",
  missing: "Could not load dependency links.",
  keyboard: "Move with WASD. Rotate with Q and E, tilt with R and F, and zoom with + and −. Press Home to fit the map.",
  resetting: "Updating map…",
  possible: "Include possible connections",
};
