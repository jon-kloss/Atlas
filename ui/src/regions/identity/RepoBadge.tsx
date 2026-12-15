// The repository's name and branch (#130). The name is the "whole
// repository" segment: it flies to the view of all of it. Both are
// repository text, inserted as text only (SDD 18.8).

import { api } from "../../api/client";
import { useRepo } from "../../state/selectors";
import { identityBar } from "../../strings/identity";
import { middleEllipsis } from "./crumbs";

const MAX_NAME = 24;
const MAX_BRANCH = 20;

function report(what: string, e: unknown): void {
  console.error(`atlas: ${what}`, e);
}

export function RepoBadge() {
  const repo = useRepo();
  if (repo == null) return null;
  const branch = repo.branch ?? null;
  const detachedAt = repo.detachedAt ?? null;
  return (
    <div className="identity-repo">
      <button
        type="button"
        className="identity-button identity-name"
        aria-label={`Show the whole repository ${repo.name}`}
        title={repo.name}
        onClick={() => void api.fitAll().catch((e: unknown) => report("fit all failed", e))}
      >
        <bdi>{middleEllipsis(repo.name, MAX_NAME)}</bdi>
      </button>
      {branch !== null && branch !== "" && (
        <span className="identity-branch" title={`Branch ${branch}`} aria-label={`Branch ${branch}`}>
          <span aria-hidden="true">⎇ </span>
          <bdi>{middleEllipsis(branch, MAX_BRANCH)}</bdi>
        </span>
      )}
      {(branch === null || branch === "") && detachedAt !== null && detachedAt !== "" && (
        <span
          className="identity-branch"
          title={identityBar.detached(detachedAt)}
          aria-label={identityBar.detached(detachedAt)}
        >
          <span aria-hidden="true">⎇ </span>
          <bdi>{identityBar.detached(detachedAt)}</bdi>
        </span>
      )}
    </div>
  );
}
