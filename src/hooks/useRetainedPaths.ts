import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { formatError } from "../lib/format";
import { findReportApp } from "../lib/appKey";
import { needsNativePath } from "../lib/ignoreApps";
import { reviewSessionFor } from "../lib/rescanRounds";
import type { UninstallReview } from "../lib/uninstallReview";
import type { CleanupReport, FullCleanupReport, InstalledApp } from "../types";

type Report = FullCleanupReport | CleanupReport | null;

/** Only display decisions are requested. A saved rule can affect a report
 * whose app has left the inventory, including its local export and receipt.
 * Keep unresolved subjects hidden until the matching response arrives. */
export function useRetainedPaths(
  paths: string[], reviews: UninstallReview[], current: Report, last: Report,
  apps: InstalledApp[], selected: InstalledApp | null, onError: (error: string) => void,
) {
  const encoded = useMemo(() => {
    if (!paths.length) return;
    const nativeRule = paths.some(needsNativePath);
    const candidates = new Set<string>();
    const add = (path?: string) => {
      if (path && (nativeRule || needsNativePath(path))) candidates.add(path);
    };
    for (const review of reviews) add(review.app.install_location);
    for (const report of new Set([current,last])) {
      if (!report) continue;
      const target = reviewSessionFor(report)?.target ?? findReportApp(report,apps,selected);
      add(target?.install_location);
      for (const row of report.item_details ?? []) add(row.path);
    }
    if (candidates.size) return JSON.stringify([...candidates]);
  }, [paths, reviews, current, last, apps, selected]);
  // Inventory refreshes can replace app objects without changing the request.
  const query = useMemo(() => encoded ? {paths, candidates: JSON.parse(encoded) as string[]} : undefined,
    [paths, encoded]);
  const [resolved, setResolved] = useState<{query: typeof query; hidden: string[]}>();
  useEffect(() => {
    if (!query) return;
    let live = true;
    const read = async () => {
      const hidden: string[] = [];
      for (let i=0; i<query.candidates.length; i+=256) {
        const batch = query.candidates.slice(i, i+256);
        const flags = await api.ignoredPathFlags(batch, query.paths);
        if (!live) return;
        if (!Array.isArray(flags) || flags.length !== batch.length || flags.some(flag => typeof flag !== "boolean")) {
          throw new Error("inventory:rules");
        }
        hidden.push(...batch.filter((_, index) => flags[index]));
      }
      if (live) setResolved({query,hidden});
    };
    // A mismatched or unreadable rules file is not permission to redisplay.
    void read().catch(() => { if (live) onError(formatError("inventory:rules")); });
    return () => {live = false;};
  }, [query, onError]);
  return useMemo(() => query
    ? paths.concat(resolved?.query === query ? resolved.hidden : query.candidates)
    : paths, [query, paths, resolved]);
}
