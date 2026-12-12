import { helper } from "./helper";

/** Adds numbers. */
export function add(a: number, b: number): number {
  return a + b;
}

// Overloads: one Function.
export function f(a: number): number;
export function f(a: string): string;
export function f(a: any): any {
  return a;
}

function* gen(): Generator<number> {
  yield 1;
}

function local() {}
export { local as renamed };

export default class {
  run() {}
}

export abstract class Shape {
  #secret = 1;
  static count = 0;
  static make = () => new Circle();
  handler = function () {};
  abstract area(): number;
  constructor(readonly name: string) {}
  get size(): number {
    return 1;
  }
  set size(v: number) {}
  static create(): Shape {
    return new Circle();
  }
  #hidden(): void {}
  over(a: number): void;
  over(a: string): void;
  over(a: any): void {}
}

class Circle extends Shape {
  area() {
    const inner = 1;
    function nested() {}
    return inner;
  }
}

export interface Store<T> {
  get(key: string): T;
  set(key: string, value: T): void;
  set(key: string, value: T, ttl: number): void;
  readonly size: number;
}

export enum Color {
  Red,
  Green,
}

export type Id = string | number;
type Hidden = { a: number };

export const LIMIT = 10;
const names = ["a", "b"];
let counter = 0;
var legacy = function () {};
const arrow = (x: number) => x * 2;
export const asyncArrow = async () => {};
const Klass = class {
  m() {}
};
const { destructured } = { destructured: 1 };

namespace Outer.Inner {
  export function deep() {}
  export const K = 1;
  const local = () => {};
}

declare module "ext" {
  export function ext(): void;
  interface Ext {
    x(): void;
  }
}

declare function ambient(x: number): string;
declare class AmbientClass {
  m(): void;
  static s(): void;
}
declare const AMB: number;

function outer() {
  const hidden = 5;
  const cb = () => {};
  [1].map(function (x) {
    return x;
  });
  class InFn {}
  function inFn() {}
  (globalThis as any).Obs = class Obs {
    observe() {}
  };
}

const obj = {
  method() {},
  arrow: () => {},
};

export default function () {}
