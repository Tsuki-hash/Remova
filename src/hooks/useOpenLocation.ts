import { useCallback, useLayoutEffect, useMemo } from "react";
import { api } from "../lib/api";
import { diagnostic, useDiagnostic, type ErrorPublisher } from "./useDiagnostic";
import { useReadFailure } from "./useReadFailure";
import { useRequestSeq } from "./useRequestSeq";

const spokenPath = (path: string) => path.replace(/\s+/g, " ").trim();

/** Accessible names collapse whitespace. Qualify just the colliding paths.
 * Position is display-only and never becomes part of the native request. */
export function useLocationLabel(items: readonly {path: string}[] | null) {
  return useMemo(() => {
    const counts = new Map<string, number>();
    for (const item of items ?? []) {
      const key = spokenPath(item.path);
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return (path: string, index: number) =>
      (counts.get(spokenPath(path)) ?? 0) > 1 ? (index + 1) + " · " + path : path;
  }, [items]);
}

/** An Explorer failure belongs to one view and its latest open request.
 * Changing the language only updates the text, never the request. */
export function useOpenLocation(owner: unknown, publish?: ErrorPublisher, describe?: (reason: string) => string) {
  const [error, setError] = useDiagnostic();
  const report = useReadFailure(publish);
  const { next, isCurrent, invalidate } = useRequestSeq();
  const clear = useCallback(() => {
    invalidate();
    setError(null);
    report(null);
  }, [invalidate, report, setError]);

  useLayoutEffect(() => {
    clear();
    return invalidate;
  }, [owner, clear, invalidate]);

  const open = useCallback(async (path: string) => {
    clear();
    const request = next();
    try {
      await api.openPath(path);
    } catch (error) {
      if (!isCurrent(request)) return;
      const reason = diagnostic(error);
      const message = () => describe ? describe(reason()) : path + ": " + reason();
      setError(message);
      report(message);
    }
  }, [clear, describe, isCurrent, next, report, setError]);

  return { open, error, clear };
}
