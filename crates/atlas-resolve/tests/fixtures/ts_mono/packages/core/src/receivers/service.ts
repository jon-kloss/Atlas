import { Store, Derived } from "./store";
import type { Repo } from "./store";
import * as st from "./store";

export class Service {
  private store: Store;
  cache = new Store();

  constructor(
    private readonly repo: Repo,
    other: st.Store,
  ) {
    this.store = other;
  }

  run(s: Store, maybe?: Store | null, many?: Store | Derived): void {
    this.store.get("field");
    this.cache.put();
    // Interface dispatch, then the return type of `find`.
    this.repo.find().name();
    s.get("param");
    maybe?.put();
    // Negative: a union of two types is not a written type.
    many.get("union");
    const local = new Store();
    local.put();
    const typed: Derived = make();
    typed.hello();
    this.helper();
  }

  helper(): Store {
    return this.store;
  }

  chain(): void {
    this.helper().put();
  }

  shadow(s: Store): void {
    // Negative: the callback's `s` has no type.
    [1].forEach((s) => {
      s.get("callback");
    });
  }

  nested(): void {
    // Before and after a function expression, `this` is the class.
    this.store.put();
    const outer = function () {
      // A function expression's own `this` is untyped: the receiver step
      // gives up, and the same-file step answers as before #406.
      this.helper();
    };
    this.cache.get("after");
  }

  #secret: Store = new Store();

  hidden(): void {
    // A private field.
    this.#secret.put();
  }
}

function make(): Derived {
  return new Derived();
}

// A function-typed parameter: a call of the value, no edge.
export function apply(pop: () => void): void {
  pop();
}

export function early(): void {
  // A top-level binding declared further down.
  later.get("early");
}

const mouse = new Store();

export function top(): void {
  // A top-level constructed binding.
  mouse.put();
}

const later = new Store();
