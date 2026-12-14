import { Store } from "./store";

// JavaScript: `new` and `this` only.
export class Legacy {
  constructor() {
    this.box = new Store();
  }
  go(arg) {
    const x = new Store();
    x.put();
    // Negative: a property assigned in the constructor is not a field.
    this.box.get("box");
    this.again();
    // Negative: no annotations in JavaScript.
    arg.put();
  }
  again() {}
}
