// The owner rule of the lit set (#518), pure so Node can test it. See litSet.ts.

/** May a writer that last lit `mine` clear the set the writers last wrote (`current`)? */
export function stillOwns(current: string | null, mine: string | null): boolean {
  return mine != null && current === mine;
}
