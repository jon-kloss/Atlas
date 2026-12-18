import { useEffect, useState } from "react";
import { api, ApiFailure, type IndexError, type RepoOverview } from "../api/client.ts";

// The card and inspector can mount after the failure, without seeing Ready.
// Share one read of the graph for that error. Only notFound confirms that
// no index is usable. Progress counts can be nonzero on a failed first open.
type Result = RepoOverview | null | undefined;
const requests = new WeakMap<IndexError, Promise<Result>>();

export function useRetainedOverview(error: IndexError | null): Result {
  const [answer, setAnswer] = useState<{ error: IndexError; result: Result }>();
  useEffect(() => {
    if (!error) return;
    let current = true;
    let request = requests.get(error);
    if (!request) {
      request = api.getRepoOverview().then(
        (o) => o.kind === "repo" ? o : undefined,
        (e: unknown) => e instanceof ApiFailure && e.error.code === "notFound" ? null : undefined,
      );
      requests.set(error, request);
    }
    void request.then((result) => {
      if (current) setAnswer({ error, result });
    });
    return () => { current = false; };
  }, [error]);
  return answer && answer.error === error ? answer.result : undefined;
}
