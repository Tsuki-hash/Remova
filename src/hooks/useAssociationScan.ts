import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { scanReservation } from "../lib/scanReservation";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import type { AssociationScanProgress } from "../lib/api";
import type { InstalledApp } from "../types";

export type ScanProgressState = AssociationScanProgress & {
  status: "running" | "stopping" | "cancelled" | "failed" | "complete";
  /** Monotonic elapsed time, frozen at the terminal state. */
  elapsedMs: number;
};
type Job = { reservation?: ReturnType<typeof scanReservation>; cancelled: boolean; timer?: ReturnType<typeof setTimeout>; cancelRequest?: Promise<void> };
export const scanCancelled = (error: unknown) =>
  (error instanceof Error ? error.message : String(error)) === "scan:cancelled";

/** Each run owns its native task and timer; late polling/results cannot publish. */
export function useAssociationScan() {
  const active = useRef<Job | null>(null);
  const [progress, setProgress] = useState<ScanProgressState | null>(null);
  const stop = useCallback((job: Job) => {
    if (job.cancelRequest) return job.cancelRequest;
    const reservation = job.reservation;
    if (!reservation) { job.cancelled = true; return Promise.resolve(); }
    job.cancelRequest = (async () => {
      if (await reservation.cancel() !== false) {
        job.cancelled = true;
        clearTimeout(job.timer);
      }
    })().finally(() => { job.cancelRequest = undefined; });
    return job.cancelRequest;
  }, []);
  useEffect(() => () => {
    const job = active.current;
    active.current = null;
    if (job) {
      clearTimeout(job.timer);
      void stop(job).catch(() => {});
    }
  }, [stop]);

  const cancel = useCallback(async () => {
    const job = active.current;
    if (!job || job.cancelled || job.cancelRequest) return;
    setProgress(p => p && { ...p, status: "stopping" });
    try {
      await stop(job);
    } finally {
      if (!job.cancelled && active.current === job) setProgress(p => p && { ...p, status: "running" });
    }
  }, [stop]);

  const runReadOnly = useCallback(async <T,>(work: (id: number) => Promise<T>, count: (result: T) => number) => {
    if (active.current) void stop(active.current).catch(() => {});
    const job: Job = { cancelled: false };
    active.current = job;
    const startedAt = performance.now();
    setProgress({ status: "running", stage: "preparing", found: 0, elapsedMs: 0 });
    try {
      const id = await api.beginAssociationScan();
      job.reservation = scanReservation(id);
      if (job.cancelled || active.current !== job) throw new Error("scan:cancelled");
      const poll = async () => {
        if (active.current !== job || job.cancelled) return;
        try {
          const p = await api.associationScanProgress(id);
          if (p && active.current === job && !job.cancelled && !job.cancelRequest) {
            setProgress({ ...p, status: "running", elapsedMs: performance.now() - startedAt });
          }
        } catch { /* Progress is advisory; the scan result carries execution errors. */ }
        if (active.current === job && !job.cancelled) job.timer = setTimeout(() => void poll(), 250);
      };
      void poll();
      const result = await work(id);
      await job.cancelRequest?.catch(() => {});
      if (job.cancelled || active.current !== job) throw new Error("scan:cancelled");
      setProgress({
        status: "complete",
        stage: "finalizing",
        found: count(result),
        elapsedMs: performance.now() - startedAt,
      });
      return result;
    } catch (error) {
      const cancelled = job.cancelled || active.current !== job || scanCancelled(error);
      if (active.current === job) {
        setProgress(p => p && {
          ...p,
          status: cancelled ? "cancelled" : "failed",
          elapsedMs: performance.now() - startedAt,
        });
      }
      if (cancelled) throw new Error("scan:cancelled", { cause: error });
      throw error;
    } finally {
      clearTimeout(job.timer);
      if (active.current === job) active.current = null;
      // Also release a reservation when invocation fails before a worker claims it.
      job.reservation?.release();
    }
  }, [stop]);
  const run = useCallback((app: InstalledApp, receipt?: number) =>
    runReadOnly(id => receipt === undefined ? api.analyze(app, id) : api.analyze(app, id, receipt), result => result.items.length), [runReadOnly]);
  const runItems = useCallback(<T,>(work: (id: number) => Promise<T[]>) =>
    runReadOnly(work, result => result.length), [runReadOnly]);
  // Inline buttons have no progress panel to catch a rejected stop.
  const cancelWithFeedback = useCallback(() => {
    void cancel().catch(error => toast.error(formatError(error, "analyze")));
  }, [cancel]);
  return { run, runItems, runReadOnly, cancel, cancelWithFeedback, progress };
}
