import type { Id } from "./shape";
import { Circle, Shape } from "./shape";

export function makeId(n: number): Id {
  return "s" + n;
}

export function total(shapes: Shape[]): number {
  let sum = 0;
  for (const s of shapes) sum += s.area();
  return sum;
}

export const unit = new Circle(1);
