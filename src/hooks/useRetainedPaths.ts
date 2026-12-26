import { useCallback, useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { findReportApp } from "../lib/appKey";
import { needsNativePath } from "../lib/ignoreApps";
import { reviewSessionFor } from "../lib/rescanRounds";
import type { UninstallReview } from "../lib/uninstallReview";
import type { CleanupReport, FullCleanupReport, InstalledApp, ScanResult } from "../types";

type Report = FullCleanupReport | CleanupReport | null;

/** Only display decisions are requested. A saved rule can affect a report
 * whose app has left the inventory, including its local export and receipt.
 * Keep unresolved subjects hidden until the matching response arrives. */
export function useRetainedPaths(
  paths: string[], reviews: UninstallReview[], current: Report, last: Report,
  apps: InstalledApp[], selected: InstalledApp | null, scan: ScanResult | null, orphan: Report, detail: InstalledApp | null,
) {
  const subjects = useMemo(() => {
    if (!paths.length) return [];
    const all = reviews.map(review => review.app.install_location);
    if (selected) all.push(selected.install_location);
    if (detail) all.push(detail.install_location);
    for (const item of scan?.items ?? []) all.push(item.path);
    for (const report of new Set([current,last,orphan])) {
      if (!report) continue;
      const target = reviewSessionFor(report)?.target ?? findReportApp(report,apps,selected);
      if (target) all.push(target.install_location);
      for (const row of report.item_details ?? []) all.push(row.path);
    }
    return all;
  }, [paths, reviews, current, last, orphan, apps, selected, detail, scan]);
  return useNativePathRules(paths,subjects);
}

const empty: string[] = [];

/** Batch rows, expanded details, scans and retained reports use the same
 * native decision contract. Unknown entries stay masked until resolved. */
export function useNativePathRules(saved: string[] | undefined, subjects: string[]) {
  const paths = saved ?? empty;
  const encoded = useMemo(() => {
    if (!paths.length) return;
    const nativeRule = paths.some(needsNativePath);
    const candidates = new Set(subjects.filter(path => path && (nativeRule || needsNativePath(path))));
    if (candidates.size) return JSON.stringify([...candidates]);
  }, [paths, subjects]);
  // Refreshes can replace app objects without changing the request. An
  // explicit retry starts a fresh check of the same rules and subjects.
  const [attempt, setAttempt] = useState(0);
  const retry = useCallback(() => setAttempt(value => value + 1), []);
  const query = useMemo(() => encoded ? {paths, candidates: JSON.parse(encoded) as string[], attempt} : undefined,
    [paths, encoded, attempt]);
  const [resolved, setResolved] = useState<{query: typeof query; hidden: string[]; failed?: boolean}>();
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
    void read().catch(() => {
      if (!live) return;
      setResolved({query,hidden:query.candidates,failed:true});
    });
    return () => {live = false;};
  }, [query]);
  const current = query && resolved?.query === query ? resolved : undefined;
  return {
    paths: useMemo(() => {
      if (!query) return paths;
      const projection = paths.concat(current?.hidden ?? query.candidates);
      Object.freeze(projection);
      return projection;
    }, [query,paths,current]),
    pending: !!query && !current,
    retry: current?.failed ? retry : undefined,
  };
}
