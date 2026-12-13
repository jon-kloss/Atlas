import { add } from "./add.js";

export function mul(a: number, b: number): number {
  let r = 0;
  for (let i = 0; i < b; i++) r = add(r, a);
  return r;
}
