import type { InstalledApp } from "../types";

/** Report identity -> the InstalledApp it was opened for. Module-level so the
 * mapping survives navigating away from the software page and back, which is
 * exactly when a report outlives its app's presence in the refreshed list.
 * Bounded and time-limited: a long session cannot retain every report's app,
 * and a stale snapshot cannot answer for a much newer report. */
const REPORT_APP_CACHE_MAX = 64;
const REPORT_APP_CACHE_TTL_MS = 24 * 60 * 60 * 1000;
const reportAppCache = new Map<string, { app: InstalledApp; at: number }>();

/** Test hook: the cache is process-level, so suites must reset it between cases. */
export function clearReportAppCache() {
  reportAppCache.clear();
}

export function cachedReportApp(identity: string): InstalledApp | undefined {
  const entry = reportAppCache.get(identity);
  if (!entry) return undefined;
  if (Date.now() - entry.at > REPORT_APP_CACHE_TTL_MS) {
    reportAppCache.delete(identity);
    return undefined;
  }
  return entry.app;
}

export function cacheReportApp(identity: string, app: InstalledApp) {
  reportAppCache.delete(identity);
  reportAppCache.set(identity, { app, at: Date.now() });
  while (reportAppCache.size > REPORT_APP_CACHE_MAX) {
    const oldest = reportAppCache.keys().next().value;
    if (oldest === undefined) break;
    reportAppCache.delete(oldest);
  }
}
