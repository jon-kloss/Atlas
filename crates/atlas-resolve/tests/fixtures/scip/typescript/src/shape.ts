export interface Shape {
  area(): number;
}

export type Id = string;

export class Circle implements Shape {
  constructor(public radius: number) {}
  area(): number {
    return Math.PI * this.radius * this.radius;
  }
}
