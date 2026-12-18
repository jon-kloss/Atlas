import { blocks } from "./blocks.ts";

export const blockSceneStrings = {
  map: blocks.canvas,
  help: "Move with arrow keys or W A S D. Rotate with Q and E, tilt with R and F. Use plus and minus to zoom. Tab focuses a building. Use arrows to move focus, Enter to select or zoom into a group, Escape to leave focus. Home fits the map.",
  root: blocks.root,
  hub: (name: string) => `hub · ${name}`,
  landmark: (path: string) => `Landmark · ${path}`,
  file: (path: string, lines: number) => `${path} · ${blocks.lines(lines)}`,
  group: (count: number) => `${count.toLocaleString("en-US")} files`,
  zoomGroup: (group: string) => `${group} · Enter to zoom in`,
  step: (n: number, name: string) => `${n}  ${name}`,
};
