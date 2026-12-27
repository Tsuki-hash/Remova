import { useReadFailure } from "./useReadFailure";
import {useCallback, useEffect, useLayoutEffect, useRef, useState} from "react";
import {pendingRevision, sharePendingRead} from "../lib/pendingSources";
import {diagnostic, useDiagnostic} from "./useDiagnostic";
import {useRequestSeq} from "./useRequestSeq";

/** Only opening reads of the same revision can join. A completed write or
 * vendor observation wakes the currently open panel, even after a remount. */
export function panelSource<T>(load: () => Promise<T>) {
  const initial = sharePendingRead(load);
  const readers = new Set<() => void>();
  return {
    initial, load, readers,
    refresh() { readers.forEach(read => read()); },
  };
}

export function usePanelRead<T>(
  source: ReturnType<typeof panelSource<T>>,
  onError: (message: string) => void,
  {onStart, clearOnStart = false}: {onStart?: () => void; clearOnStart?: boolean} = {},
) {
  const [result, setResult] = useState<T | null>(null);
  const [loadError, setLoadError] = useDiagnostic();
  const [reading, setReading] = useState(false);
  const {next, isCurrent, invalidate} = useRequestSeq();
  const mounted = useRef(false);
  const reportRead = useReadFailure(onError);
  // A rejected preflight invalidates the list like a failed read. Only its
  // own banner may retire on recovery. A failed write remains independent.
  const failRead = useCallback((error: unknown) => {
    const message = diagnostic(error);
    setLoadError(message);
    setResult(null);
    reportRead(message);
  }, [setLoadError, reportRead]);
  const callbacks = useRef({onStart, clearOnStart});
  useLayoutEffect(() => { callbacks.current = {onStart, clearOnStart}; }, [onStart, clearOnStart]);

  const scan = useCallback(async (fresh = true): Promise<T | undefined> => {
    if (!mounted.current) return;
    const request = next();
    const current = () => mounted.current && isCurrent(request);
    setReading(true);
    setLoadError(null);
    // Retire prior permissions even when the disabled rows stay visible.
    callbacks.current.onStart?.();
    if (callbacks.current.clearOnStart) setResult(null);
    try {
      while (current()) {
        const revision = pendingRevision();
        try {
          const value = await (fresh ? source.load() : source.initial(revision));
          if (!current()) return;
          if (revision !== pendingRevision()) continue;
          reportRead(null);
          setResult(value);
          return value;
        } catch (error) {
          if (!current()) return;
          if (revision !== pendingRevision()) continue;
          failRead(error);
          return;
        }
      }
    } finally {
      if (current()) setReading(false);
    }
  }, [next, isCurrent, source, reportRead, setLoadError, failRead]);

  useEffect(() => {
    mounted.current = true;
    const reload = () => { void scan(); };
    source.readers.add(reload);
    void scan(false);
    return () => {
      mounted.current = false;
      source.readers.delete(reload);
      invalidate();
    };
  }, [invalidate, scan, source]);

  // Writing ends at the native response. The read owns its own sequence
  // and busy flag. Do not hold a completed write on a superseded read.
  const afterWrite = useCallback((onCurrent?: (value:T) => void): void => {
    if (!mounted.current) { source.refresh(); return; }
    void scan().then(value => { if (value !== undefined) onCurrent?.(value); });
  }, [source, scan]);

  return {result, setResult, loadError, setLoadError, failRead, mounted, reading, scan, afterWrite};
}
