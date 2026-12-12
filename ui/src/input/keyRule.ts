// Which keys go to the map (SDD 18.8: panels handle their own input, the rest
// lands on the input surface). Pure and duck-typed so Node can test it.

export interface KeyTargets {
  /** The input surface element. */
  surface: unknown;
  /** `document.body`: where keys go when nothing has focus. */
  body: unknown;
  /** `document.documentElement` and `document`, the other places an unfocused key can land. */
  others?: readonly unknown[];
}

/**
 * A key goes to the map only when focus is on the surface or on nothing
 * (the body). Focus anywhere else, in a panel or in any other element, keeps
 * the key: Enter and Space on a panel's button must not move the camera.
 */
export function keyGoesToMap(target: unknown, where: KeyTargets): boolean {
  if (target === where.surface || target === where.body) return true;
  return (where.others ?? []).includes(target);
}
