import { tag } from "@shared/tag";
import { mul } from "@core/math/mul";

export function greet(name: string): string {
  return tag(name) + mul(1, 1);
}
