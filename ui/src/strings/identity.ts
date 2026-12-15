// Identity bar wording added by #587.

export const identityBar = {
  /** The chip where the branch goes while HEAD is detached; `id` is the short commit id. */
  detached: (id: string): string => `detached at ${id}`,
};
