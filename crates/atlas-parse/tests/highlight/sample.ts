// Greets a user.
import { readFile } from "node:fs";

interface User { name: string; age?: number }

export class Greeter<T extends User> {
  private count = 0;
  greet(user: T): string {
    this.count += 1;
    return `Hello, ${user.name} 😀`;
  }
}

export async function load(path: string): Promise<number> {
  const n = 42;
  return n > 1 ? n : 0;
}
