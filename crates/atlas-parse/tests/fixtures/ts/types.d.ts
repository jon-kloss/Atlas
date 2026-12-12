export declare function parse(input: string): number;
export declare function parse(input: number): number;
export declare class Parser {
  constructor();
  parse(): void;
}
export declare const VERSION: string;
declare namespace Legacy {
  function old(): void;
}
export interface Options {
  strict?: boolean;
}
export type Mode = "a" | "b";
declare enum E {
  A,
}
