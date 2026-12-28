import { useEffect, useState } from "react";
import { api, isDesktopRuntime } from "../api";
import type { PageRequest, SearchRun } from "../types";

export function usesPages(run: SearchRun) {
  return Boolean(
    run.page ||
      run.candidateCount > 60 ||
      (isDesktopRuntime && (run.status === "running" || run.candidateCount > run.accounts.length))
  );
}

// One small SQLite read per visible page. A fast stream of progress events
// must neither append rows to a sorted page nor continually cancel its read.
export function useDiscoveryPage(run: SearchRun, request: PageRequest, refresh: number) {
  const paged = usesPages(run);
  const [data, setData] = useState<{ key: string; result: SearchRun }>();
  const [failure, setFailure] = useState<{ key: string; message: string }>();
  const [retry, setRetry] = useState(0);
  const key = JSON.stringify([run.status, request]);
  const id = run.id;
  const running = run.status === "running";
  // Active pages already poll. A slow read must survive the separate 10s
  // overview refresh or it could be cancelled before any results arrive.
  const completedPage = running ? undefined : run.page;

  // biome-ignore lint/correctness/useExhaustiveDependencies: request is serialized in key; refetch on explicit actions and status transitions.
  useEffect(() => {
    if (!paged) return;
    let cancelled = false;
    let timer: number;
    const read = async () => {
      try {
        const result = await api.getSearchPage(id, request);
        if (cancelled) return;
        if (!result.page || result.id !== id)
          throw new Error("The page belongs to a different search. Refresh the list.");
        setData({ key, result });
        setFailure(undefined);
      } catch (reason) {
        if (!cancelled) setFailure({ key, message: String(reason) });
      }
      if (running && !cancelled) timer = window.setTimeout(read, 1500);
    };
    // Debounce typing but fetch other views as soon as the user switches.
    if (request.filter) timer = window.setTimeout(read, 175);
    else void read();
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [id, paged, key, completedPage, running, refresh, retry]);

  const page = data?.key === key && data.result.id === id ? data.result : undefined;
  const error = paged && failure?.key === key ? failure.message : undefined;
  return {
    paged,
    meta: paged ? (data?.result.page ?? run.page) : undefined,
    coverage: paged ? (data?.result.coverage ?? run.coverage) : run.coverage,
    page: paged ? page : undefined,
    loading: paged && !page && !error,
    error,
    retry: () => setRetry((value) => value + 1)
  };
}
