import type { PathDirection } from "../api/bindings";

export function pathDescription(direction: PathDirection, count: number) {
  if (!count || direction === "none") return "No indexed path in either direction.";
  const label = direction === "toFrom" ? "Only the reverse path exists · To → From" : "Shortest path · From → To";
  return label + " · " + count + " stops";
}

export const pageSize = 8;
