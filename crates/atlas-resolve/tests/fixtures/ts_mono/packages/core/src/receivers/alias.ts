// Type aliases of object types and indexed access types (#419): the types
// the calls in alias_use.ts go through.
import { Store } from "./store";

export class Engine {
  store: Store = new Store();
  start(): void {}
  stop(): void {}
}

export type EngineProps = {
  store: Engine["store"];
  start: Engine["start"];
  engine: Engine;
  // Engine has no such field or method: unknown.
  loose: Engine["missing"];
  // Not one plain key: not a written type.
  either: Engine["store" | "start"];
};

export interface Holder {
  props: EngineProps;
  deep: EngineProps["engine"]["store"];
}

// A cycle of indexed access fields: neither is known.
export type LoopA = { a: LoopB["b"] };
export type LoopB = { b: LoopA["a"] };

// An alias of a type name, not of an object type: no fields or methods.
export type Renamed = Engine;

// A subclass's own method hides a field of its base with the same name.
export class Runner {
  go(): void {}
}
export class BaseJob {
  run: Runner = new Runner();
}
export class SubJob extends BaseJob {
  run(): void {}
}
export type JobProps = { r: SubJob["run"]; base: BaseJob["run"] };

// A return type written as an indexed access.
export function engineStore(): Engine["store"] {
  return new Engine().store;
}

type Defaulted = { engine: Engine };
export default Defaulted;
