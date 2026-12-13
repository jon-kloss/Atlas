import def from "./def.js";
import def2, { a, b as c } from '../lib/mod';
import def3, * as ns from "@scope/pkg";
import * as all from "all";
import "./side-effect.css";
import {} from "empty";
export { a as aa, b } from "./reexport";
export * from "./star";
export * as q from "./star2";
export { local };
const loaded = await import("./lazy.js");
const dynamic = import(name);
const tmpl = import(`./t${n}.js`);

class Shape extends Base {
  area() {
    return this.width * this.height;
  }
  draw(ctx) {
    this.area();
    super.draw(ctx);
    ctx?.canvas.fit();
    helper?.(ctx);
    other.deep.call?.(1);
    return new Point(1, 2);
  }
}
class Sub extends ns.Parent {}
const Anon = class extends mixin(Base) {};

function local(x) {
  const lazy = new lib.Thing(x);
  const y = require("not-an-import-here-in-esm");
  return def(x) + b(c) + all.go();
}
local`tagged`;
