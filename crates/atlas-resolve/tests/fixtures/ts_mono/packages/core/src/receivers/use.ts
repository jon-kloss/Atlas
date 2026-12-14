// Imports through the barrel reach the defining files too.
import { Box, Item, Svc, apply } from "./index";
import type { Repo } from ".";

export function useAll(r: Repo): void {
  new Box().put();
  new Item().name();
  Svc();
  apply(() => {});
  r.find();
}

// Negative: a parameter shadows the imported `apply`: no edge.
export function shadowed(apply: () => void): void {
  apply();
}

// A callback's parameter of the same name does not hide the import after
// the callback.
export function afterCallback(): void {
  [1].map((apply) => apply);
  apply(() => {});
}
