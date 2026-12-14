// Calls through type aliases and indexed access types (#419).
import type { EngineProps, Holder, LoopA, Renamed } from "./alias";
import { Engine } from "./alias";

export function viaAlias(p: EngineProps): void {
  // Field of the alias, typed `Engine["store"]`: Store.get.
  p.store.get("k");
  // A field typed as a method of Engine calls that method.
  p.start();
  p.engine.stop();
  // Negative: no Resolved edge.
  p.loose.put();
  p.either.put();
}

export function viaInterface(h: Holder): void {
  h.props.store.put();
  h.deep.get("k");
}

export function viaLocal(e: Engine): void {
  const s: Engine["store"] = e.store;
  s.put();
}

// Negative: a cycle and an alias of a type name.
export function negatives(l: LoopA, r: Renamed): void {
  l.a.get("k");
  r.stop();
}

import Defaulted from "./alias";
import { engineStore, type JobProps } from "./alias";

export function more(j: JobProps, d: Defaulted): void {
  // SubJob.run, not BaseJob's field.
  j.r();
  j.base.go();
  // Through the return type `Engine["store"]`.
  engineStore().put();
  // A type alias through a default import.
  d.engine.start();
}
