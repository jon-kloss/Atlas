// Receiver types (#406): the types the calls in service.ts go through.
export class Store {
  get(key: string): string {
    return key;
  }
  put(): void {}
}

export class Item {
  name(): string {
    return "item";
  }
}

export interface Repo {
  find(): Item;
}

export class SqlRepo implements Repo {
  find(): Item {
    return new Item();
  }
}

export class Base {
  hello(): void {}
}

export class Derived extends Base {
  run(): void {
    // Inherited through `extends`.
    this.hello();
  }
}

// Same method names on an unrelated class: the fallbacks would offer them.
export class Other {
  get(): void {}
  put(): void {}
  pop(): void {}
  hello(): void {}
  name(): void {}
}
