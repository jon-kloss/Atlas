import type { Config } from "./config";
import { type Opts, load as loadIt } from "./load";
import Default, * as ns from "./ns";
import fs = require("fs");
import legacy = ns.legacy;
import "./polyfill";
export type { Shape } from "./shape";
export * from "./all";
export = Default;

interface Repo<T> extends Base<T>, other.Named {
  find(id: string): Promise<T | undefined>;
  save(item: T): Result<T>;
}

class Service<TConfig extends Config> extends Parent<TConfig> implements Repo<Item>, ns.Disposable, Plain {
  private readonly store: Map<string, Entry> = new Map();
  constructor(private repo: Repo<Item>, opts?: Opts) {
    super();
  }
  run(input: unknown): Output {
    const cfg = input as Config;
    const ok = cfg satisfies Config;
    const t: typeof defaults = defaults;
    const u: typeof ns.shared = ns.shared;
    const v = this.repo.find<Item>(1)!.then((x: Item) => x);
    this.handle?.(cfg);
    loadIt<Wrapper<Inner>>(cfg);
    return new Output(cfg, ok);
  }
  async other<TItem>(x: TItem, y: Array<Local>): Promise<void> {
    type Inner = Local | TItem;
    const z: Inner = x;
  }
}

abstract class Abs implements Plain {
  abstract go(): Local;
}

type Mapped<K> = { [P in keyof K]: Conditional<K[P]> };
type Cond<T> = T extends Array<infer U> ? Elem<U> : never;
function typeofImport<T>(a: T) {
  return foo<typeof import("./a")>(a);
}
enum Color { Red }
declare module "m" {
  export class Q extends Z {}
}
