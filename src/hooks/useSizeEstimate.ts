import { space } from "../lib/spaceMeter";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { formatSize } from "../lib/format";
import { api } from "../lib/api";
import { UPDATE_BUSY } from "../lib/nativeActivity";
import type { InstalledApp } from "../types";

type SizeEntry = { kb: number; capped: boolean };

/** Auto-estimate missing install sizes after list load. */
const sizeEstimatePath = (app: InstalledApp) => app.install_location?.trim() ?? "";

export function useSizeEstimate(apps: InstalledApp[], loading: boolean) {
  const disk = useSyncExternalStore(space.subscribe,space.revision);
  const cachedAt=useRef(disk);
  const [estimating, setEstimating] = useState(false);
  const [sizeMap, setSizeMap] = useState<Record<string, SizeEntry>>({});
  const [sizeProgress, setSizeProgress] = useState({ done: 0, total: 0 });
  const sizeCache = useRef(new Map<string, SizeEntry>());
  const inventory = useRef(new Map<string, string>());
  const activeRun = useRef<{ remaining: Set<string>; cancelled: boolean } | null>(null);
 // Native begin/cancel mutate one backend generation; keep their order even
 // when a refresh arrives while cancellation is still awaiting IPC.
  const nativeLifecycle = useRef<Promise<void>>(Promise.resolve());
 // Stop applies to the current inventory; an explicit reload starts fresh.
  const sizeSkipped = useRef(new Set<string>());

  const sizeOf = useCallback(
    (a: InstalledApp): number => {
      if (a.estimated_size_kb > 0) return a.estimated_size_kb;
      if(space.paused() || cachedAt.current!==space.revision()) return 0;
      const path = sizeEstimatePath(a);
      return (
        sizeMap[path]?.kb ??
        sizeCache.current.get(path)?.kb ??
        0
      );
    },
    [sizeMap],
  );

  const formatAppSize = useCallback(
    (a: InstalledApp): string => {
      if (a.estimated_size_kb > 0) return formatSize(a.estimated_size_kb);
      if(space.paused() || cachedAt.current!==space.revision()) return "—";
      const path = sizeEstimatePath(a);
      const est =
        sizeMap[path] ??
        sizeCache.current.get(path) ??
        null;
      if (est && est.kb > 0) {
 // file-cap walk is a floor — never show it as a complete size.
        return est.capped ? `>=${formatSize(est.kb)}` : `~${formatSize(est.kb)}`;
      }
      return "—";
    },
    [sizeMap],
  );

  useEffect(() => {
    if (cachedAt.current!==disk) {
      cachedAt.current=disk;
      sizeCache.current.clear();
      setSizeMap({});
    }
    if(space.paused()) {
      setEstimating(false);
      setSizeProgress({done:0,total:0});
      return;
    }
    const groups = new Map<string, string[]>();
    for (const a of apps) {
      const path = sizeEstimatePath(a);
      if (!path) continue;
      const group = groups.get(path) ?? [];
      group.push(JSON.stringify([a.source, a.registry_key, a.name, a.version,
        a.publisher, a.install_date, a.uninstall_string, a.quiet_uninstall_string]));
      groups.set(path, group);
    }
    const next = new Map([...groups].map(([path, identities]) => [path, JSON.stringify(identities.sort())]));
    const expired = new Set([...inventory.current].filter(([path, identity]) =>
      loading || next.get(path) !== identity).map(([path]) => path));
    for (const path of expired) {
      sizeCache.current.delete(path);
      sizeSkipped.current.delete(path);
    }
    if (expired.size) {
      setSizeMap(previous => Object.fromEntries(Object.entries(previous).filter(([path]) => !expired.has(path))));
    }
    inventory.current = loading ? new Map<string, string>() : next;
    if (loading || apps.length === 0) return;
    const pending = [
      ...new Set(
        apps
          .filter(a => !(a.estimated_size_kb > 0))
          .map(sizeEstimatePath)
          .filter(Boolean),
      ),
    ].filter((p) => !sizeCache.current.has(p) && !sizeSkipped.current.has(p));
    if (pending.length === 0) {
 // a re-run whose paths are all cached must not leave the footer spinner on.
      setEstimating(false);
      setSizeProgress({ done: 0, total: 0 });
      return;
    }

    let disposed = false;
    let flushTimer: ReturnType<typeof setTimeout> | null = null;
    // performance fix: `setSizeProgress` ran once per estimated path, so a 300-app list
    // triggered 300 App re-renders during the one phase the user is watching.
    // The counter is still exact; only the publish is coalesced.
    let progressTimer: ReturnType<typeof setTimeout> | null = null;
    const run = { remaining: new Set(pending), cancelled: false };
    activeRun.current = run;
    setEstimating(true);
    const total = pending.length;
    setSizeProgress({ done: 0, total });

    void (async () => {
      const begin = nativeLifecycle.current.then(async () => {
        if (!disposed && !run.cancelled && !space.paused() && disk===space.revision()) await api.beginSizeEstimate();
      }).catch(() => {});
      nativeLifecycle.current = begin;
      await begin;
      if (disposed || run.cancelled || disk!==space.revision()) return;
      let done = 0;
      let pendingFlush: Record<string, SizeEntry> = {};
      const flush = () => {
        const batch = pendingFlush;
        pendingFlush = {};
        flushTimer = null;
        if (disk!==space.revision() || Object.keys(batch).length === 0) return;
        setSizeMap((m) => ({ ...m, ...batch }));
      };
      const queueSet = (path: string, entry: SizeEntry) => {
        pendingFlush[path] = entry;
        if (!flushTimer) flushTimer = setTimeout(flush, 80);
      };
      const publishProgress = () => {
        if (progressTimer || disposed) return;
        progressTimer = setTimeout(() => {
          progressTimer = null;
          if (!disposed) setSizeProgress({ done, total });
        }, 120);
      };
      const settleProgress = () => {
        if (progressTimer) {
          clearTimeout(progressTimer);
          progressTimer = null;
        }
        if (!disposed) setSizeProgress({ done, total });
      };
      const workers = Array.from({ length: 2 }, async () => {
        while (pending.length > 0 && !disposed && !run.cancelled) {
          const path = pending.shift();
          if (!path) break;
          try {
            const est = await api.estimateDirSizeKb(path);
            if (disposed || run.cancelled || disk!==space.revision()) break;
            // A 0 KB result is not a stable fact (near-empty dir or a source
            // that failed silently) — leave it uncached so the next refresh
            // re-estimates instead of freezing a zero forever.
            if (est.kb > 0) {
              const entry: SizeEntry = { kb: est.kb, capped: est.capped };
              sizeCache.current.set(path, entry);
              queueSet(path, entry);
            }
          } catch (err) {
            if (disposed || run.cancelled || disk!==space.revision()) break;
            // An update slot grabbed between two estimates surfaces as
            // update:busy — stop without caching so a later refresh retries.
            if (err instanceof Error && err.message === UPDATE_BUSY) break;
            // Real failures are not cached either: the path stays
            // unestimated instead of freezing a kb:0 result forever.
          }
          run.remaining.delete(path);
          done += 1;
          publishProgress();
        }
      });
      await Promise.all(workers);
      if (flushTimer) {
        clearTimeout(flushTimer);
        flushTimer = null;
        if (!disposed) flush();
      }
      settleProgress();
      if (!disposed) {
        if (activeRun.current === run) activeRun.current = null;
        setEstimating(false);
        setSizeProgress({ done: 0, total: 0 });
      }
    })();

    return () => {
      disposed = true;
      if (activeRun.current === run) activeRun.current = null;
      if (flushTimer) {
        clearTimeout(flushTimer);
        flushTimer = null;
      }
      if (progressTimer) {
        clearTimeout(progressTimer);
        progressTimer = null;
      }
      setEstimating(false);
    };
  }, [apps, loading, disk]);

  const stopSizeEstimate = useCallback(async () => {
    const run = activeRun.current;
    if (!run) return;
    run.cancelled = true;
 // Capture BOTH queued and in-flight paths synchronously. Refreshes can
 // start a new run before old native calls return; cancellation is per run.
    run.remaining.forEach(path => sizeSkipped.current.add(path));
    setEstimating(false);
    setSizeProgress({ done: 0, total: 0 });
    try {
      const cancel = nativeLifecycle.current.then(() => api.cancelSizeEstimate()).then(() => {});
      nativeLifecycle.current = cancel.catch(() => {});
      await cancel;
    } catch {
 // ignore
    }
  }, []);

  return { estimating, sizeProgress, stopSizeEstimate, sizeOf, formatAppSize };
}
