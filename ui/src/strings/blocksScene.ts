export const blockSceneStrings = {
  map: "Interactive file blocks",
  help: "Move with arrow keys or W A S D. Rotate with Q and E, tilt with R and F. Use plus and minus to zoom. Tab focuses a building. Use arrows to move focus, Enter to select or zoom into a group, Escape to leave focus. Home fits the map.",
  root: "Root",
  file: (path: string, lines: number) => `${path} · ${lines.toLocaleString("en-US")} lines`,
  group: (count: number) => `${count.toLocaleString("en-US")} files`,
  zoomGroup: (group: string) => `${group} · Enter to zoom in`,
  step: (n: number, name: string) => `${n}  ${name}`,
};
