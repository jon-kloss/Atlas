const fs = require("fs");

/** Adds. */
function add(a, b) {
  return a + b;
}

function* gen() {}

class Animal {
  #name = "x";
  static kind = "animal";
  speak = () => {};
  handler = function () {};
  constructor(name) {
    this.name = name;
  }
  get label() {
    return this.name;
  }
  static create() {
    return new Animal("a");
  }
  #hidden() {}
}

const Dog = class extends Animal {
  bark() {}
};

const MAX = 3;
let counter = 0;
var legacy = function () {};
const arrow = (x) => x * 2;
const cb = [1].map(function (x) {
  return x;
});
const { a, b } = { a: 1, b: 2 };

const config = {
  method() {},
  arrow: () => {},
};

function outer() {
  const hidden = 1;
  const inner = () => {};
  function named() {}
  class InFn {}
  globalThis.Obs = class Obs {
    observe() {}
  };
  setTimeout(function () {}, 1);
}

(function () {
  function iife() {}
})();

export default () => {};
export const exp = () => {};
export { add as plus, MAX };
