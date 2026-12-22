import { zulu as zoom, alpha, Left } from "./left";
import { Right } from "./right";
export function run(l: Left, r: Right) {
  /*é*/ zoom(); zoom(); alpha();
  l.hit(r.hit());
  zoom();
}
zoom();
